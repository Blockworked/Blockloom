use blockloom_core::{
    audibility::Route,
    blocks::{Instruction, InstructionKind, Strand},
    hearing::{
        Caption, CaptionBoard, Decision, Ear, HearingCue, HearingFrame, HearingPath, HearingPlan,
        MAX_OCCURRENCES, MAX_RAYS, validate,
    },
    physics::query::{self, QueryFilter, QueryHit, QueryOutcome, QueryRequest, QueryService},
    project::Project,
    scene::Mode,
    sound::SoundBus,
    soundscape::Soundscape,
    value::Value,
    vm::{Effect, Event, Vm},
};
use std::cell::Cell;

#[derive(Clone, Copy, Default)]
enum Door {
    #[default]
    Clear,
    Corner,
    Shut,
    Denied,
    Overflow,
}

#[derive(Default)]
struct Wall {
    door: Door,
    rays: Cell<u32>,
}

impl QueryService for Wall {
    fn run(&self, request: &QueryRequest, _: &QueryFilter, _: usize) -> QueryOutcome {
        self.rays.set(self.rays.get() + 1);
        let QueryRequest::Ray {
            from,
            to,
            all: true,
        } = request
        else {
            panic!("expected a ray")
        };
        let mut out = QueryOutcome::default();
        match self.door {
            Door::Denied => return QueryOutcome::failed("budget"),
            Door::Overflow => {
                out.overflow = true;
                return out;
            }
            Door::Clear => return out,
            _ => {}
        }
        let fraction = (4.0 - from[0]) / (to[0] - from[0]);
        let point = std::array::from_fn(|i| from[i] + fraction * (to[i] - from[i]));
        if !(0.0..1.0).contains(&fraction)
            || (matches!(self.door, Door::Corner) && (3.0..4.0).contains(&point[2]))
        {
            return out;
        }
        let distance = (point[0] - from[0]).hypot(point[2] - from[2]);
        out.hits.push(QueryHit {
            actor: "wall".into(),
            body: None,
            collider: "wall#solid".into(),
            subshape: 0,
            point,
            normal: [(from[0] - 4.0).signum(), 0.0, 0.0],
            distance,
            fraction,
            started_inside: false,
            trigger: false,
        });
        out
    }
}

fn cue() -> HearingCue {
    HearingCue {
        sound: "bell".into(),
        player: "player".into(),
        listeners: vec!["guard".into(), "guard".into()],
        message: "investigate".into(),
        caption: "bell.rings".into(),
        directional: true,
        ..Default::default()
    }
}

fn plan(cues: Vec<HearingCue>, is_3d: bool) -> HearingPlan {
    HearingPlan::new(
        &Soundscape {
            hearing: cues,
            ..Default::default()
        },
        is_3d,
    )
}

fn play(sound: &str) -> Effect {
    Effect::PlaySound {
        actor: "switch".into(),
        at: Some("ringer".into()),
        sound: sound.into(),
        volume: 1.0,
        pitch: 1.0,
        bus: SoundBus::Sfx,
        loop_: false,
    }
}

fn locate(id: &str) -> Option<Ear> {
    let position = match id {
        "ringer" => [1., 0., 1.],
        "guard" | "player" => [7., 0., 1.],
        "deaf" => [100., 0., 1.],
        _ => return None,
    };
    Some(Ear {
        actor: id.to_owned(),
        position,
        right: [1., 0., 0.],
    })
}

#[test]
fn long_localized_captions_keep_opposite_directions_distinct() {
    let plan = plan(vec![cue()], true);
    let mut frame = HearingFrame::default();
    for (right, side) in [(1., "Gauche"), (-1., "Droite")] {
        query::with_service(&Wall::default(), 3, || {
            frame.listen(
                &plan,
                &[play("bell")],
                true,
                |id| {
                    Some(Ear {
                        right: [right, 0., 0.],
                        ..locate(id)?
                    })
                },
                |key| match key {
                    "bell.rings" => "鐘".repeat(250),
                    "Left" => "Gauche".into(),
                    "Right" => "Droite".into(),
                    _ => panic!("unexpected key"),
                },
                |_, _, _, _| {},
            );
        });
        assert_eq!(frame.captions.len(), 1);
        let text = &frame.captions[0].text;
        assert_eq!(text.chars().count(), 240);
        assert!(text.ends_with(&format!(" [{side}]")));
    }
}

#[test]
fn open_door_bends_one_shared_path_and_shut_door_never_reveals_the_bell() {
    let mut frame = HearingFrame::default();
    for (door, path, expected) in [
        (Door::Clear, HearingPath::Direct, Some(Route::Direct)),
        (Door::Corner, HearingPath::Direct, None),
        (Door::Corner, HearingPath::Opening, Some(Route::Bent)),
        (Door::Shut, HearingPath::Opening, None),
        (Door::Denied, HearingPath::Opening, None),
        (Door::Overflow, HearingPath::Opening, None),
    ] {
        let plan = plan(vec![HearingCue { path, ..cue() }], true);
        let wall = Wall {
            door,
            ..Default::default()
        };
        let mut trace = Vec::new();
        query::with_service(&wall, 3, || {
            frame.listen(
                &plan,
                &[play("bell")],
                true,
                locate,
                |key| match key {
                    "bell.rings" => "Cloche".into(),
                    "Left" => "Gauche".into(),
                    _ => panic!("unexpected key"),
                },
                |id, source, _, answer| trace.push((id, source.to_string(), answer)),
            );
        });
        assert_eq!(trace.len(), 2);
        assert_eq!(trace[0], trace[1]);
        assert_eq!(frame.rejected(0), expected.is_none());
        if let Some(route) = expected {
            let Decision::Heard(heard) = trace[0].2 else {
                panic!("missing cue")
            };
            assert_eq!(heard.route, route);
            assert_eq!(wall.rays.get(), heard.rays);
            assert_eq!(
                frame.messages,
                [Event::Heard {
                    actor: "guard".into(),
                    message: "investigate".into()
                }]
            );
            assert_eq!(frame.captions.len(), 1);
            assert_eq!(frame.captions[0].text, "Cloche [Gauche]");
        } else {
            assert!(frame.messages.is_empty());
            assert!(frame.captions.is_empty());
        }
    }
}

#[test]
fn flat_radius_is_inclusive_and_independent_of_player_and_pause() {
    let mut frame = HearingFrame::default();
    let mut cue = cue();
    cue.player = "deaf".into();
    cue.radius = 6.;
    let mut global = play("bell");
    let mut looping = play("bell");
    if let Effect::PlaySound { at, .. } = &mut global {
        *at = None;
    }
    if let Effect::PlaySound { loop_, .. } = &mut looping {
        *loop_ = true;
    }
    let tape = [play("bell"), global, looping, play("ambient")];
    let flat = |id: &str| {
        let mut ear = locate(id)?;
        if id == "guard" {
            ear.position[2] = 5000.;
        }
        Some(ear)
    };
    for (radius, active, count) in [(6., true, 1), (5.9, true, 0), (6., false, 0)] {
        cue.radius = radius;
        let plan = plan(vec![cue.clone()], false);
        query::with_service(&Wall::default(), 42, || {
            frame.listen(&plan, &tape, active, flat, str::to_owned, |_, _, _, _| {});
        });
        assert_eq!(frame.messages.len(), count);
        assert!(frame.captions.is_empty());
        assert!(frame.rejected(0));
        assert!((1..4).all(|index| !frame.rejected(index)));
    }
    let plan = plan(
        vec![HearingCue {
            player: String::new(),
            ..cue
        }],
        false,
    );
    frame.listen(&plan, &tape, true, |_| None, str::to_owned, |_, _, _, _| {});
    assert!(!frame.rejected(0));
    assert!(frame.messages.is_empty());
}

#[test]
fn priority_wins_under_pressure_without_reusing_a_previous_acceptance() {
    for count in [1, 8, 32, 64] {
        for ears in [100, 500] {
            let quiet = HearingCue {
                listeners: (0..ears).map(|n| n.to_string()).collect(),
                path: HearingPath::Direct,
                ..cue()
            };
            let important = HearingCue {
                sound: "alarm".into(),
                priority: 1,
                ..cue()
            };
            let plan = plan(vec![quiet, important], true);
            let mut tape = vec![play("bell"); count];
            tape.push(play("alarm"));
            let wall = Wall::default();
            let mut frame = HearingFrame::default();
            query::with_service(&wall, 7, || {
                frame.listen(
                    &plan,
                    &tape,
                    true,
                    |id| {
                        locate(id).or_else(|| {
                            Some(Ear {
                                actor: id.into(),
                                position: [5., 0., id.parse::<f32>().ok()? * 0.01],
                                right: [1., 0., 0.],
                            })
                        })
                    },
                    str::to_owned,
                    |_, _, _, _| {},
                );
            });
            assert_eq!(
                frame.stats.skipped,
                tape.len().saturating_sub(MAX_OCCURRENCES)
            );
            assert!(frame.stats.rays_reserved <= MAX_RAYS);
            assert_eq!(frame.stats.rays_reserved, wall.rays.get());
            assert!(!frame.rejected(count));
            assert_eq!(frame.captions[0].priority, 1);
            if count > 1 || ears == 500 {
                assert!(frame.stats.unevaluated > 0);
            }
            frame.listen(&plan, &tape, true, locate, str::to_owned, |_, _, _, _| {});
            assert!(frame.rejected(count));
            assert!(frame.captions.is_empty());
            assert!(frame.messages.is_empty());
        }
    }
}

#[test]
fn gates_repeat_by_occurrence_and_pickups_coalesce_without_hiding_an_alarm() {
    let mut board = CaptionBoard::default();
    let caption = |id, text: &str, group, priority| Caption {
        id,
        text: text.to_owned(),
        group,
        priority,
    };
    board.push(caption(1, "Gate", None, 1));
    board.push(caption(1, "Gate", None, 1));
    board.push(caption(2, "Gate", None, 1));
    assert_eq!(board.take_update().unwrap().len(), 2);
    board.advance(0.1);
    assert!(board.take_update().is_none());
    assert_eq!(
        board.lines().iter().map(|row| row.id).collect::<Vec<_>>(),
        [2, 1]
    );
    board.advance(3.0);
    board.push(caption(2, "Gate", None, 1));
    assert!(board.take_update().unwrap().is_empty());
    assert!(board.take_update().is_none());
    for id in 3..13 {
        board.push(caption(id, "Coin", Some(1), 2));
    }
    assert_eq!(board.lines()[0].text, "Coin (10)");
    board.push(caption(13, "Warning", None, 3));
    for id in 14..30 {
        board.push(caption(id, "Chirp", None, 0));
    }
    assert_eq!(board.lines().len(), 3);
    assert_eq!(board.lines()[0].text, "Warning");
    assert_eq!(board.lines()[1].text, "Coin (10)");
    board.clear();
    assert!(board.lines().is_empty());
    board.push(caption(29, "Late", None, 1));
    assert!(board.lines().is_empty());
    board.restart();
    board.push(caption(1, "Gate", None, 1));
    assert_eq!(board.take_update().unwrap()[0].text, "Gate");
}

#[test]
fn grouped_caption_refresh_beats_older_ties_and_keeps_the_row_id() {
    let mut board = CaptionBoard::default();
    for (id, text) in [
        (1, "Coin"),
        (2, "Gate"),
        (3, "Bell"),
        (4, "Coin"),
        (5, "Drum"),
    ] {
        board.push(Caption {
            id,
            text: text.to_owned(),
            group: (text == "Coin").then_some(1),
            priority: 1,
        });
    }
    let lines = board.take_update().unwrap();
    assert_eq!(
        lines.iter().map(|row| row.id).collect::<Vec<_>>(),
        [5, 1, 3]
    );
    assert_eq!(lines[1].text, "Coin (2)");
}

#[test]
fn private_messages_only_start_the_listener_and_never_accept_wire_input() {
    let mut project = Project::starter("Bell", Mode::ThreeD);
    let guard = project.actors[0].id.clone();
    assert!(project.actors.len() > 1);
    for actor in &mut project.actors {
        actor.graph.strands = vec![
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenMessage {
                        name: "bell".into(),
                    }),
                    Instruction::new(InstructionKind::Say {
                        text: Value::text("alert"),
                    }),
                ],
            )
            .into(),
        ];
    }
    let mut vm = Vm::new();
    vm.load(&project);
    let event = Event::Heard {
        actor: guard.clone(),
        message: "bell".into(),
    };
    assert!(serde_json::to_string(&event).is_err());
    assert!(
        serde_json::from_str::<Event>(r#"{"Heard":{"actor":"guard","message":"bell"}}"#).is_err()
    );
    vm.fire(event);
    let mut effects = vec![];
    vm.tick_at(1., 1., &mut effects);
    assert_eq!(
        effects,
        [Effect::Say {
            actor: guard,
            text: "alert".into()
        }]
    );
    vm.fire(Event::Message("bell".into()));
    effects.clear();
    vm.tick_at(2., 2., &mut effects);
    assert_eq!(effects.len(), project.actors.len());
}

#[test]
fn empty_documents_round_trip_and_invalid_rules_explain_the_fix() {
    let old = Soundscape::default();
    assert!(serde_json::to_value(old).unwrap().get("hearing").is_none());
    let mut a = cue();
    assert!(validate(&[a.clone()], false).is_ok());
    assert!(
        validate(&[a.clone(), a.clone()], true)
            .unwrap_err()
            .contains("one rule")
    );
    a.radius = 46.;
    assert!(validate(&[a.clone()], true).is_err());
    assert!(validate(&[a.clone()], false).is_ok());
    a.caption = "界".repeat(43);
    assert!(validate(&[a.clone()], false).is_err());
    a.caption.clear();
    a.message.clear();
    assert!(validate(&[a], false).is_err());
}

#[test]
fn scene_edits_keep_hearing_bound_to_the_authored_actor() {
    let mut p = Project::starter("Bell", Mode::TwoD);
    let id = p.actors[0].id.clone();
    let name = p.actors[0].name.clone();
    p.world.soundscape.hearing = vec![HearingCue {
        player: name.to_ascii_lowercase(),
        listeners: vec![name.clone(), id.clone()],
        radius: 500.,
        ..cue()
    }];
    p.actors[1].graph.push_strand(Strand::with_instructions(
        0,
        0,
        vec![Instruction::new(InstructionKind::StopEmitterSound {
            sound: Value::text("bell"),
            target: Value::text(&name),
        })],
    ));
    p.rename_actor(&id, "Scout").unwrap();
    let row = &p.world.soundscape.hearing[0];
    assert_eq!(row.player, "Scout");
    assert_eq!(row.listeners, ["Scout", id.as_str()]);
    let s = p.actors[1].graph.strands.last().unwrap();
    let InstructionKind::StopEmitterSound { target, .. } = &s.instructions[0].kind else {
        panic!("expected emitter control")
    };
    assert_eq!(target, &Value::text("Scout"));
    p.switch_mode(Mode::ThreeD);
    assert_eq!(p.world.soundscape.hearing[0].radius, 5.);
    p.world.soundscape.hearing[0].radius = 30.;
    p.switch_mode(Mode::TwoD);
    assert_eq!(p.world.soundscape.hearing[0].radius, 900.);
    assert!(p.remove_actor(&id));
    let row = &p.world.soundscape.hearing[0];
    assert!(!row.player.is_empty());
    assert_ne!(row.player, id);
    assert!(row.listeners.is_empty());
    let s = p.actors[0].graph.strands.last().unwrap();
    let InstructionKind::StopEmitterSound { target, .. } = &s.instructions[0].kind else {
        panic!("expected emitter control")
    };
    assert_eq!(target, &Value::text(&row.player));
}

#[test]
fn id_references_beat_names_before_and_after_a_rename() {
    let mut p = Project::starter("Bell", Mode::TwoD);
    p.actors[0].id = "a".into();
    p.actors[0].name = "Guard".into();
    p.actors[1].id = "Guard".into();
    p.actors[1].name = "Scout".into();
    p.world.soundscape.hearing = vec![HearingCue {
        player: "Guard".into(),
        listeners: vec!["Guard".into(), "GUARD".into(), "Scout".into()],
        ..cue()
    }];
    p.actors[1].graph.push_strand(Strand::with_instructions(
        0,
        0,
        ["Guard", "GUARD", "Scout", "me", "myself"]
            .into_iter()
            .map(|target| {
                Instruction::new(InstructionKind::StopEmitterSound {
                    sound: Value::text("bell"),
                    target: Value::text(target),
                })
            })
            .collect::<Vec<_>>(),
    ));
    p.rename_actor("a", "SCOUT").unwrap();
    let row = &p.world.soundscape.hearing[0];
    assert_eq!(row.player, "Guard");
    assert_eq!(row.listeners, ["Guard", "a", "Guard"]);
    let s = p.actors[1].graph.strands.last().unwrap();
    for (ins, expected) in s
        .instructions
        .iter()
        .zip(["Guard", "a", "Guard", "me", "myself"])
    {
        let InstructionKind::StopEmitterSound { target, .. } = &ins.kind else {
            panic!("expected emitter control")
        };
        assert_eq!(target, &Value::text(expected));
    }
    assert!(p.remove_actor("a"));
    let row = &p.world.soundscape.hearing[0];
    assert_eq!(row.player, "Guard");
    assert_eq!(row.listeners, ["Guard", "Guard"]);
}

#[test]
fn deleted_players_stay_missing_when_their_names_and_ids_are_reused() {
    let mut p = Project::starter("Bell", Mode::TwoD);
    let mut guard = p.actors[0].clone();
    guard.id = "guard".into();
    guard.name = "Guard".into();
    p.actors[0] = guard.clone();
    p.world.soundscape.hearing = vec![HearingCue {
        player: "Guard".into(),
        ..cue()
    }];
    assert!(p.remove_actor("guard"));
    let missing = p.world.soundscape.hearing[0].player.clone();
    assert!(!missing.is_empty() && !missing.eq_ignore_ascii_case("Guard"));
    assert!(p.world.soundscape.hearing[0].listeners.is_empty());
    assert!(!p.remove_actor("guard"));
    p.add_actor(guard);
    p.world.soundscape.hearing.push(HearingCue {
        sound: "whistle".into(),
        player: "guard".into(),
        ..cue()
    });
    p.rename_actor("guard", "Warden").unwrap();
    assert!(p.remove_actor("guard"));
    let rows = &p.world.soundscape.hearing;
    assert_eq!(rows[0].player, missing);
    assert_ne!(rows[1].player, missing);
    assert!(!rows[1].player.is_empty() && !rows[1].player.eq_ignore_ascii_case("guard"));
    assert!(validate(rows, false).is_ok());
}

#[test]
fn hearing_edits_choose_a_wire_safe_id_for_unusable_names() {
    for name in [
        "other".to_owned(),
        "North, South".to_owned(),
        "声".repeat(43),
    ] {
        let mut p = Project::starter("Bell", Mode::TwoD);
        let id = "g".repeat(100);
        p.actors[0].id = id.clone();
        p.actors[0].name = "Player".into();
        p.actors[1].id = "other".into();
        p.world.soundscape.hearing = vec![HearingCue {
            listeners: vec!["Player".into()],
            ..cue()
        }];
        p.rename_actor(&id, &name).unwrap();
        let row = &p.world.soundscape.hearing[0];
        assert_eq!(row.player, id);
        assert_eq!(row.listeners, [id]);
        assert!(validate(&p.world.soundscape.hearing, false).is_ok());
    }
}

//! The VR starter template, played with a headset that isn't there.

use super::vr_player::{Game, Headset, RESTING};
use super::*;
use bevy_rapier3d::prelude::Velocity;
use blockloom_core::vr_player::TurnMode;

/// The VR starter with its player stood at `x`, `z`.
fn starter(x: f32, z: f32) -> Game {
    let mut project =
        blockloom_core::physics::sample::build("vr-starter", "T", Mode::ThreeD).unwrap();
    let player = project
        .actors
        .iter_mut()
        .find(|actor| actor.name == "Player")
        .unwrap();
    let id = player.id.clone();
    let place = player.components.placement_mut();
    place.position = [x, place.position[1], z];
    Game::play(project, &id)
}

#[test]
fn the_vr_starters_popper_knocks_a_can_down() {
    let mut game = starter(0.0, 0.0);
    let popper = game.named("Popper");
    let lying = game.place(&popper) - game.origin();
    let reach = |grip: f32| Headset {
        hand: lying.to_array(),
        grip,
        ..RESTING
    };
    game.tick(reach(0.0));
    game.tick(reach(1.0));
    // Barrel forward, a little over a can for the drop on the way.
    let can = game.place(&game.named("Can")) - game.origin();
    let aim = |trigger: f32| Headset {
        hand: [can.x, 1.28, -1.0],
        held: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        grip: 1.0,
        trigger,
        ..RESTING
    };
    for _ in 0..40 {
        game.tick(aim(0.0));
    }
    assert_eq!(game.number("cans down"), 0.0);
    for _ in 0..90 {
        game.tick(aim(1.0));
    }
    assert!(game.number("cans down") >= 1.0);
}

#[test]
fn the_vr_starters_frame_can_be_climbed() {
    let mut game = starter(4.0, -2.4);
    let start = game.origin();
    let hold = |y: f32, grip: f32| Headset {
        hand: [0.0, y, -3.0 - start.z],
        grip,
        ..RESTING
    };
    game.tick(hold(1.6, 0.0));
    game.tick(hold(1.6, 1.0));
    for step in 1..=30 {
        game.tick(hold(1.6 - 0.6 * step as f32 / 30.0, 1.0));
    }
    let up = game.origin().y - start.y;
    assert!((up - 0.6).abs() < 0.05, "{up}");
    // Let go with the hand still, which throws nobody anywhere.
    for _ in 0..12 {
        game.tick(hold(1.0, 1.0));
    }
    for _ in 0..180 {
        game.tick(hold(1.0, 0.0));
    }
    let down = game.origin().y - start.y;
    assert!(down.abs() < 0.03, "{down}");
}

#[test]
fn the_vr_starters_wrist_menu_sets_comfort_and_tidies() {
    blockloom_core::vr_player::reset();
    let mut game = starter(0.0, 0.0);
    let cube = game.named("Cube");
    let stood = game.place(&cube);
    let fire = |game: &mut Game, event| {
        game.app.world_mut().non_send_mut::<Engine>().fire(event);
        for _ in 0..10 {
            game.tick(RESTING);
        }
    };
    use blockloom_core::value::Evaluated;
    use blockloom_core::vm::Event;
    for (widget, value) in [
        ("smooth turning", Evaluated::Bool(true)),
        ("vignette", Evaluated::Number(20.0)),
    ] {
        let sense = blockloom_core::sense::UiSense {
            value: value.clone(),
            text: String::new(),
            shown: true,
        };
        game.ui.insert(widget.into(), sense);
        fire(
            &mut game,
            Event::UiChanged {
                id: widget.into(),
                value,
            },
        );
    }
    let engine = game.app.world().non_send::<Engine>();
    let (_, play) = crate::vr_player::player_of(engine, 0).unwrap();
    assert_eq!(play.sticks.unwrap().turn, TurnMode::Smooth);
    assert_eq!(play.player.vignette, 20.0);

    // Knocked off the table, then put back by the menu.
    let entity = game.app.world().non_send::<Engine>().entities[&cube];
    let mut world = game.app.world_mut().entity_mut(entity);
    world.get_mut::<Velocity>().unwrap().linear = Vec3::new(0.0, 3.0, -5.0);
    for _ in 0..30 {
        game.tick(RESTING);
    }
    assert!(game.place(&cube).distance(stood) > 2.0);
    let id = "tidy up".to_owned();
    fire(&mut game, Event::UiClicked { id });
    assert!(game.place(&cube).distance(stood) < 0.05);
    blockloom_core::vr_player::reset();
}

#[test]
fn the_vr_starters_graphics_menu_selects_modes_and_clears_the_rate_override() {
    use blockloom_core::quality::Setting;
    use blockloom_core::value::Evaluated;
    use blockloom_core::vm::{Effect, Event};

    #[derive(Resource, Default)]
    struct Choices(Vec<(Setting, String)>);
    let mut game = starter(0.0, 0.0);
    game.app.init_resource::<Choices>().add_systems(
        FixedUpdate,
        (|effects: Res<PendingEffects>, mut choices: ResMut<Choices>| {
            for effect in &effects.0 {
                if let Effect::SetRenderSetting { setting, value } = effect {
                    choices.0.push((*setting, value.clone()));
                }
            }
        })
        .after(SimStep::Common)
        .before(SimStep::ClearEffects),
    );
    for (index, mode) in ["Battery", "Clarity", "Balanced", "Performance"]
        .into_iter()
        .enumerate()
    {
        let id = "graphics mode".to_owned();
        let value = Evaluated::Number((index + 1) as f64);
        game.ui.insert(
            id.clone(),
            blockloom_core::sense::UiSense {
                value: value.clone(),
                text: String::new(),
                shown: true,
            },
        );
        game.app
            .world_mut()
            .non_send_mut::<Engine>()
            .fire(Event::UiChanged { id, value });
        for _ in 0..8 {
            game.tick(RESTING);
        }
        let mut choices = game.app.world_mut().resource_mut::<Choices>();
        assert_eq!(
            choices.0,
            [
                (Setting::VrRefreshHz, "0".into()),
                (Setting::VrMode, mode.into())
            ]
        );
        choices.0.clear();
    }
}

#[test]
fn the_vr_starters_gloves_sit_on_the_hands_and_close_with_the_grip() {
    let mut game = starter(0.0, 0.0);
    let [glove, fingers, left] =
        ["Right glove", "Right fingers", "Left glove"].map(|name| game.named(name));
    let raised = |grip: f32| Headset {
        hand: [0.4, 1.3, 0.2],
        grip,
        ..RESTING
    };
    for _ in 0..20 {
        game.tick(raised(0.0));
    }
    let hand = game.origin() + Vec3::new(0.4, 1.3, 0.2);
    assert!(game.place(&glove).distance(hand) < 0.05);
    let open = game.place(&fingers) - hand;
    // Straight ahead of the fist, but for a natural curl.
    assert!(open.y < -0.05 && open.x > 0.0, "{open}");
    for _ in 0..20 {
        game.tick(raised(1.0));
    }
    let closed = game.place(&fingers) - hand;
    assert!(closed.x < open.x - 0.02, "{open} then {closed}");

    // The hand nobody holds isn't there, and nor are its fingers.
    let sight = |id: &str| {
        let entity = game.app.world().non_send::<Engine>().entities[id];
        *game.app.world().get::<Visibility>(entity).unwrap()
    };
    assert_ne!(sight(&glove), Visibility::Hidden);
    assert_ne!(sight(&fingers), Visibility::Hidden);
    assert_eq!(sight(&left), Visibility::Hidden);
    assert_eq!(sight(&game.named("Left fingers")), Visibility::Hidden);
}

#[test]
fn the_vr_starters_toys_come_when_called_and_the_bat_points_ahead() {
    let mut game = starter(0.0, 0.0);
    let cube = game.named("Cube");
    // From up and behind, looking down at the cube over the bare table edge.
    let from = game.place(&cube) - game.origin() + Vec3::new(-0.6, 0.9, 1.4);
    let way = (game.place(&cube) - game.origin() - from).normalize();
    let call = |grip: f32| Headset {
        hand: from.to_array(),
        points: way.to_array(),
        grip,
        ..RESTING
    };
    game.tick(call(0.0));
    let picked = blockloom_core::grab::reachable((0, blockloom_core::grab::Hand::Right));
    assert_eq!(picked, cube);
    for _ in 0..90 {
        game.tick(call(1.0));
    }
    let held = || blockloom_core::grab::held((0, blockloom_core::grab::Hand::Right));
    assert_eq!(held(), cube);
    game.tick(call(0.0));

    let bat = game.named("Bat");
    let lying = game.place(&bat) - game.origin();
    let take = |hand: Vec3, grip: f32| Headset {
        hand: hand.to_array(),
        grip,
        ..RESTING
    };
    game.tick(take(lying, 0.0));
    game.tick(take(lying, 1.0));
    assert_eq!(held(), bat);
    let up = Vec3::new(0.0, 1.5, -0.4);
    for _ in 0..40 {
        game.tick(take(up, 1.0));
    }
    // Its far end stands out of the front of the fist.
    let middle = game.place(&bat) - game.origin();
    assert!(middle.distance(up - Vec3::Z * 0.32) < 0.05, "{middle}");
}

#[test]
fn a_held_crate_cannot_push_its_player() {
    let mut game = starter(0.0, 0.0);
    let item = game.named("Crate");
    for _ in 0..60 {
        game.tick(RESTING);
    }
    let start = game.origin();
    let from = game.place(&item) - start;
    let hold = |at: Vec3| Headset {
        hand: at.to_array(),
        grip: 1.0,
        ..RESTING
    };
    game.tick(hold(from));
    for i in 1..=60 {
        game.tick(hold(from.lerp(Vec3::Y * 0.2, i as f32 / 60.0)));
    }
    for i in 1..=90 {
        game.tick(hold(Vec3::Y * (0.2 + i as f32 * 0.005)));
    }
    let moved = game.origin() - start;
    assert!(
        game.app
            .world()
            .resource::<crate::grab::HeldNow>()
            .actors()
            .any(|id| id == item)
    );
    assert!(moved.length() < 0.03, "{moved:?}");
    assert!((game.place(&item) - start - Vec3::Y * 0.65).length() < 0.05);

    // The same sweep should hit the crate only after the grip opens.
    let ahead = Vec3::new(0.0, 0.55, 0.9);
    for _ in 0..20 {
        game.tick(hold(ahead));
    }
    let sweep = |game: &mut Game| {
        use bevy::ecs::system::RunSystemOnce;
        let player = game.player.clone();
        game.app
            .world_mut()
            .run_system_once(move |access: crate::controller::ControllerAccess| {
                access.scope(0, || {
                    blockloom_core::physics::controller::probe_move(&player, [0.0, 0.0, 1.2])
                        .unwrap()[2]
                })
            })
            .unwrap()
    };
    assert!(sweep(&mut game) > 1.15);
    game.tick(Headset {
        grip: 0.0,
        ..hold(ahead)
    });
    assert!(sweep(&mut game) < 0.6);
}

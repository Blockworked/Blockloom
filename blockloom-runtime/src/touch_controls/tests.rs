use super::*;
use crate::engine::{Dimension, InsertEngine};
use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
use blockloom_core::input::{InputBinding, InputConfig};
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_core::sense::Sensors;
use blockloom_core::touch_controls::{self as core, Button, Reads, Side, Stick};
use blockloom_core::ui::{UiElement, UiTouchControl, UiWidget};
use blockloom_core::vm::Event;
use blockloom_ui::touch::{MIN_SIZE, Places, covered};

const WIDE: Vec2 = Vec2::new(800.0, 360.0);

/// A running game whose scene listens for `keys` and `actions`.
fn game(keys: &[&str], actions: &[&str]) -> App {
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::TwoD);
    engine.running = true;
    engine.window_focused = true;
    engine.project = project(keys, actions);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::input::InputPlugin))
        .insert_resource(Dimension(Mode::TwoD))
        .insert_resource(TouchControls {
            automatic: true,
            wanted: true,
            ..default()
        })
        .init_resource::<UiManager>()
        .init_resource::<crate::sound::SoundState>()
        .add_message::<WindowFocused>()
        .add_message::<crate::module::WorldRebuilt>()
        .insert_engine(engine)
        .add_systems(
            Update,
            (
                follow,
                draw,
                crate::ui_systems::touch,
                crate::world::publish_sensors,
            )
                .chain(),
        );
    app.world_mut().spawn((
        Window {
            resolution: (WIDE.x as u32, WIDE.y as u32).into(),
            ..default()
        },
        PrimaryWindow,
    ));
    app.world_mut().write_message(crate::module::WorldRebuilt);
    app.update();
    app
}

fn project(keys: &[&str], actions: &[&str]) -> Project {
    let mut project = Project::starter("Touch", Mode::TwoD);
    project.actors.truncate(1);
    project.actors[0].components = Default::default();
    project.actors[0].graph = Default::default();
    let keys = keys
        .iter()
        .map(|key| InstructionKind::WhenKeyPressed { key: (*key).into() });
    let actions = actions
        .iter()
        .map(|action| InstructionKind::WhenActionPressed {
            action: (*action).into(),
        });
    for kind in keys.chain(actions) {
        let mut strand = Strand::new(0, 0);
        strand.instructions.push(Instruction::new(kind));
        project.actors[0].graph.strands.push(strand.into());
    }
    project
}

fn touch(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    app.world_mut().write_message(TouchInput {
        phase,
        position,
        window: Entity::PLACEHOLDER,
        force: None,
        id,
    });
}

/// One touch message and the frame it lands in.
fn finger(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    touch(app, id, phase, position);
    app.update();
}

fn thumbs(app: &App) -> &TouchControls {
    app.world().resource::<TouchControls>()
}

#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
#[test]
fn changing_seats_rebuilds_buttons_and_releases_the_old_finger() {
    use crate::server::{ClientInput, Following, ServerLink, ServerTick};
    struct Guest(u8);
    impl ServerLink for Guest {
        fn ticks(&mut self) -> Vec<ServerTick> {
            Vec::new()
        }
        fn send(&mut self, _: ClientInput) {}
        fn editor(&mut self, _: blockloom_protocol::EditorMessage) {}
        fn is_running(&self) -> bool {
            true
        }
        fn remote(&self) -> bool {
            true
        }
        fn seat(&self) -> u8 {
            self.0
        }
    }

    let mut app = game(&["q"], &["Fire", "Interact P2", "Jump P3"]);
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.project.multiplayer.enabled = true;
        let input = &mut engine.project.settings.input;
        input.add_player_actions();
        for (name, seat) in [("Interact", 1), ("Jump", 2)] {
            input.actions.push(input.player_copy(name, seat).unwrap());
        }
    }
    let labels = |app: &App| {
        thumbs(app)
            .shown
            .buttons
            .iter()
            .map(|b| b.label.clone())
            .collect::<Vec<_>>()
    };
    let local = labels(&app);
    assert!(local.iter().any(|s| s == "Fire"));
    app.insert_resource(Following::new(Box::new(Guest(1))));
    app.update();
    assert_eq!(labels(&app), ["Interact"]);
    let at = button(&app, "Interact");
    finger(&mut app, 17, TouchPhase::Started, at);
    assert!(sensed(|s| s.actions["Interact"].held));
    app.insert_resource(Following::new(Box::new(Guest(2))));
    app.update();
    assert_eq!(labels(&app), ["Jump"]);
    assert!(sensed(
        |s| !s.actions["Interact"].held && !s.actions["Jump"].held
    ));
    app.world_mut().remove_resource::<Following>();
    app.update();
    assert_eq!(labels(&app), local);
}

fn button(app: &App, label: &str) -> Vec2 {
    let thumbs = thumbs(app);
    let i = thumbs.shown.buttons.iter().position(|b| b.label == label);
    thumbs.places.buttons[i.expect("a button")]
        .expect("a place")
        .center()
}

/// Where a finger pushes the first stick this far.
fn stick(app: &App, x: f32, y: f32) -> Vec2 {
    let place = thumbs(app).places.sticks[0];
    place.center() + Vec2::new(x, -y) * place.width() * 0.4
}

fn keys() -> Vec<String> {
    let mut keys: Vec<String> = blockloom_core::sense::read(|s| s.keys.iter().cloned().collect());
    keys.sort();
    keys
}

fn sensed<T>(read: impl FnOnce(&Sensors) -> T) -> T {
    blockloom_core::sense::read(read)
}

const ARROWS: [&str; 5] = [
    "left arrow",
    "right arrow",
    "up arrow",
    "down arrow",
    "space",
];

#[test]
fn a_stick_and_a_button_hold_their_keys_at_once() {
    let mut app = game(&ARROWS, &[]);
    let (right, space) = (stick(&app, 1.0, 0.0), button(&app, "Space"));
    finger(&mut app, 1, TouchPhase::Started, right);
    assert_eq!(keys(), ["right arrow"]);
    finger(&mut app, 2, TouchPhase::Started, space);
    assert_eq!(keys(), ["right arrow", "space"]);
    // A key goes down once, however long the finger stays.
    let keyboard = |app: &App| {
        app.world()
            .resource::<ButtonInput<KeyCode>>()
            .just_pressed(KeyCode::Space)
    };
    assert!(keyboard(&app));
    app.update();
    assert!(!keyboard(&app));
    assert_eq!(keys(), ["right arrow", "space"]);

    let diagonal = stick(&app, -0.8, 0.8);
    finger(&mut app, 1, TouchPhase::Moved, diagonal);
    assert_eq!(keys(), ["left arrow", "space", "up arrow"]);
    finger(&mut app, 1, TouchPhase::Ended, diagonal);
    assert_eq!(keys(), ["space"]);
    finger(&mut app, 2, TouchPhase::Canceled, space);
    assert!(keys().is_empty());
}

#[test]
fn a_tap_inside_one_frame_still_presses_for_one() {
    let mut app = game(&["space"], &[]);
    let space = button(&app, "Space");
    touch(&mut app, 1, TouchPhase::Started, space);
    finger(&mut app, 1, TouchPhase::Ended, space);
    assert_eq!(keys(), ["space"]);
    app.update();
    assert!(keys().is_empty());
    assert!(!thumbs(&app).claims(1));
}

/// Puts a piece of the game's interface on screen.
fn widget(app: &mut App, id: &str, kind: UiKind, centre: Vec2, size: Vec2) {
    let entity = app
        .world_mut()
        .spawn((
            ComputedNode { size, ..default() },
            UiGlobalTransform::from_translation(centre),
        ))
        .id();
    let mut manager = app.world_mut().resource_mut::<UiManager>();
    manager.show(UiElement {
        id: id.into(),
        kind,
        ..default()
    });
    manager.take_pending();
    manager.attach(id, entity);
}

/// What the game was told since last asked.
fn events(app: &mut App) -> Vec<Event> {
    std::mem::take(&mut app.world_mut().non_send_mut::<Engine>().forwarded)
}

#[test]
fn a_physical_tap_inside_one_frame_reaches_the_bound_action_once() {
    let mut app = game(&["space"], &["Jump"]);
    app.world_mut().non_send_mut::<Engine>().authority = false;
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Space,
            logical_key: bevy::input::keyboard::Key::Space,
            state,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    }
    app.update();
    assert_eq!(
        events(&mut app),
        [Event::Key("space".into()), Event::Action("jump".into())]
    );
    assert!(keys().is_empty());
    assert!(sensed(
        |s| s.actions["Jump"].pressed && s.actions["Jump"].held
    ));
    app.update();
    assert!(events(&mut app).is_empty());
    assert!(sensed(
        |s| s.actions["Jump"].released && !s.actions["Jump"].held
    ));
}

#[test]
fn a_control_keeps_its_touch_from_the_game() {
    let mut app = game(&["space"], &[]);
    app.world_mut().non_send_mut::<Engine>().authority = false;
    // A backdrop behind everything, which answers nothing itself.
    widget(&mut app, "hud", UiKind::Panel, WIDE / 2.0, WIDE);
    let space = button(&app, "Space");
    finger(&mut app, 1, TouchPhase::Started, space);
    assert!(thumbs(&app).claims(1));
    // Only the key and the action it is bound to: no touch, no click.
    let pressed = [Event::Key("space".into()), Event::Action("jump".into())];
    assert_eq!(events(&mut app), pressed);
    finger(&mut app, 1, TouchPhase::Ended, space);
    app.update();
    assert!(!thumbs(&app).claims(1));
    assert!(events(&mut app).is_empty());
    // Anywhere else stays the game's own touch.
    finger(&mut app, 2, TouchPhase::Started, Vec2::new(400.0, 60.0));
    assert!(!thumbs(&app).claims(2));
    assert!(events(&mut app).contains(&Event::Touched));
}

#[test]
fn the_games_own_buttons_come_first() {
    let mut app = game(&["space"], &[]);
    app.world_mut().non_send_mut::<Engine>().authority = false;
    let space = button(&app, "Space");
    widget(&mut app, "buy", UiKind::Button, space, Vec2::splat(60.0));
    finger(&mut app, 1, TouchPhase::Started, space);
    finger(&mut app, 1, TouchPhase::Ended, space);
    assert!(keys().is_empty());
    let clicked = |e: &Event| matches!(e, Event::UiClicked { .. });
    assert_eq!(events(&mut app).iter().filter(|e| clicked(e)).count(), 1);
}

#[test]
fn losing_focus_lets_go_until_a_finger_lands_again() {
    let mut app = game(&ARROWS, &[]);
    let (right, space) = (stick(&app, 1.0, 0.0), button(&app, "Space"));
    finger(&mut app, 1, TouchPhase::Started, right);
    finger(&mut app, 2, TouchPhase::Started, space);
    let focus = |app: &mut App, focused| {
        app.world_mut().write_message(WindowFocused {
            window: Entity::PLACEHOLDER,
            focused,
        });
        app.update();
    };
    focus(&mut app, false);
    assert!(keys().is_empty());
    assert!(thumbs(&app).shown.is_empty());
    focus(&mut app, true);
    finger(&mut app, 1, TouchPhase::Moved, right);
    assert!(keys().is_empty());
    finger(&mut app, 3, TouchPhase::Started, space);
    assert_eq!(keys(), ["space"]);
}

#[test]
fn pausing_lets_go_and_leaves_only_escape() {
    let mut app = game(&["space", "escape"], &[]);
    let space = button(&app, "Space");
    finger(&mut app, 1, TouchPhase::Started, space);
    assert_eq!(keys(), ["space"]);
    let pause = |app: &mut App, on| {
        app.world_mut().non_send_mut::<Engine>().paused = on;
        app.update();
    };
    pause(&mut app, true);
    assert!(keys().is_empty());
    assert_eq!(thumbs(&app).shown.buttons.len(), 1);
    let escape = button(&app, "Esc");
    finger(&mut app, 2, TouchPhase::Started, escape);
    assert_eq!(keys(), ["escape"]);
    pause(&mut app, false);
    // Escape is still under its finger; the old press needs a new touch.
    assert_eq!(keys(), ["escape"]);
}

#[test]
fn a_new_scene_drops_what_it_has_no_control_for() {
    let mut app = game(&["left arrow", "right arrow", "space", "e"], &[]);
    let (right, e) = (stick(&app, 1.0, 0.0), button(&app, "E"));
    finger(&mut app, 1, TouchPhase::Started, right);
    finger(&mut app, 2, TouchPhase::Started, e);
    assert_eq!(keys(), ["e", "right arrow"]);
    let enter = |app: &mut App, keys: &[&str]| {
        app.world_mut().non_send_mut::<Engine>().project = project(keys, &[]);
        app.world_mut().write_message(crate::module::WorldRebuilt);
        app.update();
    };
    // Walking through a door keeps walking.
    enter(&mut app, &["left arrow", "right arrow", "q"]);
    assert_eq!(keys(), ["right arrow"]);
    enter(&mut app, &["q"]);
    assert!(keys().is_empty());
    // The finger that lost its button isn't the game's touch either.
    assert!(thumbs(&app).claims(2));
    app.world_mut().non_send_mut::<Engine>().running = false;
    app.update();
    assert!(thumbs(&app).shown.is_empty());
}

#[test]
fn actions_read_the_stick_whatever_they_are_bound_to() {
    let mut app = game(&[], &["Move", "Jump"]);
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let input = &mut engine.project.settings.input;
        *input = InputConfig::default();
        input.add_player_actions();
        // A rebind changes the key, and not the button.
        for action in &mut input.actions {
            if action.name == "Jump" {
                action.bindings = vec![InputBinding::Key { key: "k".into() }];
            }
        }
    }
    app.world_mut().write_message(crate::module::WorldRebuilt);
    app.update();
    let (half, jump) = (stick(&app, 0.0, 0.6), button(&app, "Jump"));
    finger(&mut app, 1, TouchPhase::Started, half);
    finger(&mut app, 2, TouchPhase::Started, jump);
    let (vector, held) = sensed(|s| (s.actions["Move"].vector, s.actions["Move"].held));
    assert!(
        held && vector[0].abs() < 0.01 && vector[1] > 0.4 && vector[1] < 0.75,
        "{vector:?}"
    );
    assert!(sensed(|s| s.actions["Jump"].pressed));
    app.update();
    assert!(sensed(
        |s| s.actions["Jump"].held && !s.actions["Jump"].pressed
    ));
    finger(&mut app, 2, TouchPhase::Ended, jump);
    assert!(sensed(|s| s.actions["Jump"].released));
    finger(&mut app, 1, TouchPhase::Ended, half);
    assert_eq!(sensed(|s| s.actions["Move"].vector), [0.0; 2]);
}

#[test]
fn a_keyboard_puts_them_away_and_a_touch_brings_them_back() {
    let mut app = game(&["space"], &[]);
    let space = button(&app, "Space");
    finger(&mut app, 1, TouchPhase::Started, space);
    let window = Entity::PLACEHOLDER;
    let key = |app: &mut App, state| {
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Space,
            logical_key: bevy::input::keyboard::Key::Space,
            state,
            text: None,
            repeat: false,
            window,
        });
        app.update();
    };
    key(&mut app, ButtonState::Pressed);
    // The keyboard took the key over, so the finger can't release it.
    assert_eq!(keys(), ["space"]);
    assert!(thumbs(&app).shown.is_empty());
    key(&mut app, ButtonState::Released);
    assert!(keys().is_empty());
    finger(&mut app, 2, TouchPhase::Started, Vec2::new(300.0, 80.0));
    app.update();
    assert_eq!(thumbs(&app).shown.buttons.len(), 1);
}

#[test]
fn a_headset_shows_none() {
    let mut app = game(&["space"], &[]);
    assert_eq!(thumbs(&app).shown.buttons.len(), 1);
    app.insert_resource(crate::xr::Headset::default());
    app.update();
    assert!(thumbs(&app).shown.buttons.is_empty());
}

#[test]
fn a_drag_outside_the_controls_turns_the_view() {
    let mut app = game(&["space"], &["Look"]);
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.project.settings.input.add_player_actions();
    }
    app.world_mut().write_message(crate::module::WorldRebuilt);
    app.update();
    let space = button(&app, "Space");
    finger(&mut app, 1, TouchPhase::Started, Vec2::new(400.0, 100.0));
    finger(&mut app, 1, TouchPhase::Moved, Vec2::new(410.0, 95.0));
    assert_eq!(sensed(|s| s.mouse_delta), [20.0, -10.0]);
    finger(&mut app, 2, TouchPhase::Started, space);
    finger(&mut app, 2, TouchPhase::Moved, space + Vec2::new(30.0, 0.0));
    assert_eq!(sensed(|s| s.mouse_delta), [0.0, 0.0]);
    assert_eq!(keys(), ["space"]);
}

#[test]
fn every_key_a_button_can_hold_has_a_physical_one() {
    let punctuation = "-=/.,;'`[]\\".chars().map(String::from);
    let named = blockloom_core::sense::KEY_NAMES
        .iter()
        .map(|k| k.to_string());
    for key in punctuation.chain(named) {
        let asked = Reads {
            keys: vec![key],
            ..default()
        };
        let reads = Reads::default().with(&asked);
        let made = core::controls(&reads, &InputConfig::default());
        let sides = made.sticks.iter().flat_map(|s| &s.sides);
        let drives = sides.chain(made.buttons.iter().map(|b| &b.drive));
        for key in drives.flat_map(|d| &d.keys) {
            assert!(key_code(key).is_some(), "{key} has no key");
        }
    }
}

fn many(sticks: usize, buttons: usize) -> Controls {
    let labels = ["Jump", "Fire", "Interact", "Crouch", "Sprint", "E", "Q"];
    let mut all: Vec<Button> = (0..buttons)
        .map(|i| Button {
            label: labels[i % labels.len()].into(),
            ..default()
        })
        .collect();
    all.push(Button {
        label: "Esc".into(),
        menu: true,
        ..default()
    });
    let mut stick = Stick::default();
    stick.answers = [true; 4];
    stick.sides[Side::Left as usize].keys = vec!["left arrow".into()];
    Controls {
        sticks: vec![stick; sticks],
        buttons: all,
        look: false,
    }
}

#[test]
fn controls_fit_small_screens_both_ways_up() {
    let phones = [
        (Vec2::new(568.0, 320.0), [44.0, 0.0, 44.0, 21.0]),
        (Vec2::new(320.0, 568.0), [0.0, 44.0, 0.0, 34.0]),
        (Vec2::new(360.0, 740.0), [0.0; 4]),
        (Vec2::new(800.0, 360.0), [0.0; 4]),
        (Vec2::new(1280.0, 800.0), [0.0; 4]),
    ];
    for (size, insets) in phones {
        for sticks in 0..=2 {
            let controls = many(sticks, 6);
            let places = Places::of(&controls, Room { size, insets }, &[]);
            let mut all = places.sticks.clone();
            for place in &places.buttons {
                all.push(place.unwrap_or_else(|| panic!("no room at {size} with {sticks}")));
            }
            let safe =
                touch::Rect::new(insets[0], insets[1], size.x - insets[2], size.y - insets[3]);
            for (i, a) in all.iter().enumerate() {
                let what = format!("{a:?} at {size} with {sticks} sticks");
                assert!(a.width() >= MIN_SIZE && a.height() >= MIN_SIZE, "{what}");
                assert!(safe.contains(a.min) && safe.contains(a.max), "{what}");
                for b in &all[i + 1..] {
                    assert!(!a.overlaps(b), "{what} covers {b:?}");
                }
            }
        }
    }
}

#[test]
fn automatic_controls_keep_clear_of_the_games_own() {
    let own = |x, y, size| touch::Rect::new(x, y, x + size, y + size);
    let layouts = [
        // Tall and wide, with a stick and two buttons in the corners.
        (
            Vec2::new(390.0, 800.0),
            [
                own(24.0, 644.0, 132.0),
                own(282.0, 692.0, 84.0),
                own(206.0, 712.0, 64.0),
            ],
        ),
        (
            Vec2::new(800.0, 360.0),
            [
                own(24.0, 204.0, 132.0),
                own(692.0, 252.0, 84.0),
                own(740.0, 10.0, 50.0),
            ],
        ),
    ];
    for (size, beside) in layouts {
        let room = Room {
            size,
            insets: [0.0; 4],
        };
        let places = Places::of(&many(1, 4), room, &beside);
        let all = places.buttons.iter().map(|p| p.expect("room for it"));
        for place in all.chain(places.sticks.iter().copied()) {
            assert_eq!(covered(place, &beside), None, "{place:?} at {size}");
        }
    }
}

/// Puts one of the game's own controls on screen.
fn own(app: &mut App, id: &str, touch: UiTouch, centre: Vec2, size: Vec2) {
    let entity = app
        .world_mut()
        .spawn((
            ComputedNode { size, ..default() },
            UiGlobalTransform::from_translation(centre),
        ))
        .id();
    let mut manager = app.world_mut().resource_mut::<UiManager>();
    manager.show_widget(UiWidget {
        element: UiElement {
            id: id.into(),
            kind: UiKind::Panel,
            ..default()
        },
        touch,
        ..default()
    });
    manager.take_pending();
    manager.attach(id, entity);
}

fn hold(action: &str) -> UiTouch {
    UiTouch {
        control: UiTouchControl::Hold,
        action: action.into(),
        ..default()
    }
}

fn push(action: &str) -> UiTouch {
    UiTouch {
        control: UiTouchControl::Stick,
        action: action.into(),
        ..default()
    }
}

/// A game with a player's usual actions, which reads `actions`.
fn player(keys: &[&str], actions: &[&str]) -> App {
    let mut app = game(keys, actions);
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    engine.project.settings.input = InputConfig::default();
    engine.project.settings.input.add_player_actions();
    app.world_mut().write_message(crate::module::WorldRebuilt);
    app.update();
    app
}

const PAD: Vec2 = Vec2::new(300.0, 180.0);
const HOP: Vec2 = Vec2::new(500.0, 180.0);

fn labels(app: &App) -> Vec<String> {
    let shown = &thumbs(app).shown;
    shown.buttons.iter().map(|b| b.label.clone()).collect()
}

fn held(action: &str) -> bool {
    sensed(|s| s.actions.get(action).is_some_and(|a| a.held))
}

#[test]
fn a_games_own_stick_and_button_work_together_and_replace_the_automatic_ones() {
    let mut app = player(&["q"], &["Move", "Jump"]);
    assert_eq!(thumbs(&app).shown.sticks.len(), 1);
    assert!(labels(&app).contains(&"Jump".into()));
    own(&mut app, "pad", push("Move"), PAD, Vec2::splat(120.0));
    own(&mut app, "hop", hold("Jump"), HOP, Vec2::splat(64.0));
    app.update();
    // The key nothing of the game's own holds keeps its button.
    assert!(thumbs(&app).shown.sticks.is_empty());
    assert_eq!(labels(&app), ["Q"]);

    finger(&mut app, 1, TouchPhase::Started, PAD + Vec2::new(24.0, 0.0));
    finger(&mut app, 2, TouchPhase::Started, HOP);
    let vector = sensed(|s| s.actions["Move"].vector);
    assert!(vector[0] > 0.3 && vector[0] < 0.7, "{vector:?}");
    assert!(sensed(|s| s.actions["Jump"].pressed));
    assert!(thumbs(&app).presses("hop") && thumbs(&app).presses("pad"));
    // The stick keeps its finger however far that goes.
    finger(&mut app, 1, TouchPhase::Moved, Vec2::new(10.0, 180.0));
    assert_eq!(sensed(|s| s.actions["Move"].vector), [-1.0, 0.0]);
    finger(&mut app, 2, TouchPhase::Ended, HOP);
    assert!(sensed(|s| s.actions["Jump"].released));
    assert_eq!(sensed(|s| s.actions["Move"].vector), [-1.0, 0.0]);

    // Hidden, it lets go and the automatic one is back.
    let mut manager = app.world_mut().resource_mut::<UiManager>();
    manager.get_mut("pad").unwrap().visible = false;
    app.update();
    assert_eq!(sensed(|s| s.actions["Move"].vector), [0.0; 2]);
    assert_eq!(thumbs(&app).shown.sticks.len(), 1);
    assert!(thumbs(&app).claims(1));
}

#[test]
fn a_games_own_control_never_leaves_its_action_held() {
    type Change = fn(&mut App);
    let ways: [(&str, Change); 7] = [
        ("closed", |app| {
            app.world_mut()
                .resource_mut::<UiManager>()
                .hide("hop", false);
        }),
        ("disabled", |app| {
            let mut manager = app.world_mut().resource_mut::<UiManager>();
            manager.get_mut("hop").unwrap().enabled = false;
        }),
        ("behind a dialog", |app| {
            let far = Vec2::new(60.0, 60.0);
            own(app, "ask", UiTouch::default(), far, Vec2::splat(50.0));
            let mut manager = app.world_mut().resource_mut::<UiManager>();
            manager.get_mut("ask").unwrap().modal = true;
        }),
        ("new scene", |app| {
            app.world_mut().resource_mut::<UiManager>().clear();
            app.world_mut().write_message(crate::module::WorldRebuilt);
        }),
        ("paused", |app| {
            app.world_mut().non_send_mut::<Engine>().paused = true;
        }),
        ("stopped", |app| {
            app.world_mut().non_send_mut::<Engine>().running = false;
        }),
        ("unfocused", |app| {
            app.world_mut().write_message(WindowFocused {
                window: Entity::PLACEHOLDER,
                focused: false,
            });
        }),
    ];
    for (name, change) in ways {
        let mut app = player(&["space"], &["Jump"]);
        own(&mut app, "hop", hold("Jump"), HOP, Vec2::splat(64.0));
        app.update();
        finger(&mut app, 1, TouchPhase::Started, HOP);
        assert!(held("Jump"), "{name}");
        assert!(!keys().is_empty(), "{name}");
        change(&mut app);
        app.update();
        assert!(thumbs(&app).actions.is_empty(), "{name}");
        assert!(keys().is_empty(), "{name}");
        // Moving the old finger doesn't press it again.
        finger(&mut app, 1, TouchPhase::Moved, HOP);
        assert!(thumbs(&app).actions.is_empty(), "{name}");
    }
}

#[test]
fn a_paused_games_menu_can_still_have_controls() {
    let mut app = player(&[], &["Jump"]);
    own(&mut app, "hop", hold("Jump"), HOP, Vec2::splat(64.0));
    app.world_mut().non_send_mut::<Engine>().paused = true;
    app.update();
    finger(&mut app, 1, TouchPhase::Started, HOP);
    assert!(thumbs(&app).presses("hop"));
}

#[test]
fn touch_only_widgets_follow_the_automatic_controls() {
    let mut app = player(&["q"], &["Jump"]);
    let only = UiTouch {
        touch_only: true,
        ..hold("Jump")
    };
    own(&mut app, "hop", only, HOP, Vec2::splat(64.0));
    app.update();
    let shows = |app: &App| {
        let manager = app.world().resource::<UiManager>();
        manager.shown(manager.get("hop").unwrap())
    };
    assert!(shows(&app));
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::KeyW,
        logical_key: bevy::input::keyboard::Key::Character("w".into()),
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    assert!(!shows(&app) && labels(&app).is_empty());
    // The designer draws it whatever the author's hands are on.
    app.world_mut().non_send_mut::<Engine>().running = false;
    app.update();
    assert!(shows(&app));
    app.world_mut().non_send_mut::<Engine>().running = true;
    app.update();
    assert!(!shows(&app));
    finger(&mut app, 1, TouchPhase::Started, Vec2::new(300.0, 80.0));
    app.update();
    assert!(shows(&app));
    assert_eq!(labels(&app), ["Q"]);
}

#[test]
fn the_switch_turns_off_only_the_automatic_ones() {
    let mut app = player(&["q"], &["Move", "Jump"]);
    own(&mut app, "hop", hold("Jump"), HOP, Vec2::splat(64.0));
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    engine.project.settings.input.touch_controls = false;
    app.update();
    assert!(thumbs(&app).shown.is_empty());
    finger(&mut app, 1, TouchPhase::Started, HOP);
    assert!(held("Jump"));
}

#[test]
fn a_small_control_answers_a_fingertip_and_the_nearest_wins() {
    let mut app = player(&[], &["Jump", "Sprint"]);
    own(&mut app, "hop", hold("Jump"), HOP, Vec2::splat(20.0));
    let beside = HOP + Vec2::new(30.0, 0.0);
    own(&mut app, "run", hold("Sprint"), beside, Vec2::splat(20.0));
    app.update();
    finger(&mut app, 1, TouchPhase::Started, HOP + Vec2::new(0.0, 21.0));
    assert!(thumbs(&app).presses("hop"));
    finger(
        &mut app,
        2,
        TouchPhase::Started,
        HOP + Vec2::new(16.0, 14.0),
    );
    assert!(thumbs(&app).presses("run"));
}

#[test]
fn the_mouse_can_try_a_games_own_control() {
    let mut app = player(&[], &["Jump"]);
    own(&mut app, "hop", hold("Jump"), HOP, Vec2::splat(64.0));
    app.update();
    let mut windows = app.world_mut().query::<&mut Window>();
    let mut window = windows.single_mut(app.world_mut()).unwrap();
    window.set_cursor_position(Some(HOP));
    let mouse = |app: &mut App, state| {
        app.world_mut()
            .write_message(bevy::input::mouse::MouseButtonInput {
                button: MouseButton::Left,
                state,
                window: Entity::PLACEHOLDER,
            });
        app.update();
    };
    mouse(&mut app, ButtonState::Pressed);
    app.update();
    assert!(held("Jump"));
    mouse(&mut app, ButtonState::Released);
    assert!(!held("Jump"));
}

#[test]
fn a_stick_with_an_action_each_way_moves_its_knob() {
    let mut app = game(&[], &["Left", "Right"]);
    let touch = UiTouch {
        left: "Left".into(),
        right: "Right".into(),
        ..push("")
    };
    own(&mut app, "pad", touch, PAD, Vec2::splat(120.0));
    own(&mut app, "knob", UiTouch::default(), PAD, Vec2::splat(40.0));
    let mut manager = app.world_mut().resource_mut::<UiManager>();
    manager.get_mut("knob").unwrap().parent = "pad".into();
    app.update();
    // On the knob is on the stick, and up is nowhere to go.
    finger(&mut app, 1, TouchPhase::Started, PAD);
    finger(
        &mut app,
        1,
        TouchPhase::Moved,
        PAD + Vec2::new(200.0, -10.0),
    );
    assert!(held("Right") && !held("Left"));
    let knob = |app: &App| {
        app.world()
            .resource::<UiManager>()
            .get("knob")
            .unwrap()
            .push
    };
    assert_eq!(knob(&app), [40.0, 0.0]);
    finger(&mut app, 1, TouchPhase::Ended, PAD);
    assert_eq!(knob(&app), [0.0, 0.0]);
    assert!(!held("Right"));
}

#[test]
fn a_picture_makes_a_round_button_that_keeps_its_name() {
    let mut app = player(&[], &["Jump"]);
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    let actions = &mut engine.project.settings.input.actions;
    let jump = actions.iter_mut().find(|a| a.name == "Jump").unwrap();
    jump.touch_image = "assets/jump.png".into();
    jump.touch_label = "Leap over things".into();
    app.world_mut().write_message(crate::module::WorldRebuilt);
    app.update();
    app.update();
    let i = labels(&app).iter().position(|l| l == "Leap over things");
    let place = thumbs(&app).places.buttons[i.unwrap()].unwrap();
    assert_eq!(place.width(), place.height());
    // With no file to show, the words are there instead.
    let mut texts = app.world_mut().query::<&Text>();
    assert!(texts.iter(app.world()).any(|t| t.0 == "Leap over things"));
    let mut named = app.world_mut().query::<&AccessibilityNode>();
    let spoken = |n: &AccessibilityNode| n.label() == Some("Leap over things");
    assert!(named.iter(app.world()).any(spoken));
}

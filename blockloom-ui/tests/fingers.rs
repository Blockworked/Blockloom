//! Touch at play without a renderer: fingers in, held keys and actions, the
//! interface's presses and the controls' paint out.

use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
use blockloom_core::input::InputConfig;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Mode;
use blockloom_core::ui_layers::Composed;
use blockloom_core::ui_tree::UiScreen;
use blockloom_core::vm::Event;
use blockloom_ui::{Act, Around, Draw, Player, Viewport};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard};

const PAD: [f32; 2] = [300., 180.];
const HOP: [f32; 2] = [500., 180.];
const BUY: [f32; 2] = [400., 40.];
const WORLD: [f32; 2] = [400., 300.];

/// What running code reads is watched for the whole process.
static ONE_GAME: Mutex<()> = Mutex::new(());

struct Game {
    player: Player,
    input: InputConfig,
    actors: Vec<Actor>,
    paused: bool,
    automatic: bool,
    _alone: MutexGuard<'static, ()>,
}

fn widget(name: &str, kind: &str, [x, y]: [f32; 2], size: f32, more: Value) -> Value {
    let mut node = json!({
        "name": name,
        "widget": {"kind": kind, "caption": name},
        "place": {
            "mode": {"Anchored": {"anchor_min": [0., 0.], "anchor_max": [0., 0.],
                "pivot": [0., 0.], "position": [x - size / 2., y - size / 2.]}},
            "size": [size, size],
        },
    });
    let fields = more.as_object().unwrap().clone();
    node.as_object_mut().unwrap().extend(fields);
    node
}

fn hop() -> Value {
    widget(
        "hop",
        "Panel",
        HOP,
        64.,
        json!({"touch": {"control": "Hold", "action": "Jump"}}),
    )
}

fn game(keys: &[&str], actions: &[&str], nodes: Value) -> Game {
    let alone = ONE_GAME.lock().unwrap_or_else(|e| e.into_inner());
    let mut project = Project::starter("Touch", Mode::TwoD);
    project.actors.truncate(1);
    let mut actor = project.actors[0].clone();
    actor.graph = Default::default();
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
        actor.graph.strands.push(strand.into());
    }
    let mut input = InputConfig::default();
    input.add_player_actions();
    let mut game = Game {
        player: Player::default(),
        input,
        actors: vec![actor],
        paused: false,
        automatic: true,
        _alone: alone,
    };
    game.player.set_touch(true);
    game.load(nodes);
    game
}

impl Game {
    fn load(&mut self, nodes: Value) {
        let screen: UiScreen = serde_json::from_value(json!({ "nodes": nodes })).unwrap();
        self.player.load(Composed {
            document: screen.lower().unwrap(),
            ..Default::default()
        });
        self.player.enter(&self.actors, &self.input);
        self.player.set_viewport(
            Viewport {
                physical: [1600, 720],
                scale_factor: 2.,
            },
            [0.; 4],
        );
        self.frame();
    }

    fn frame(&mut self) {
        self.player.frame(0.);
        self.player.arrange(&Around {
            input: &self.input,
            paused: self.paused,
            automatic: self.automatic,
        });
    }

    /// One sample of the fingers, and the tick and frame after it.
    fn fingers(&mut self, down: &[(u64, [f32; 2])]) -> [f32; 2] {
        let turned = self.player.fingers(down);
        self.player.ticked();
        self.frame();
        turned
    }

    fn button(&self, label: &str) -> [f32; 2] {
        let thumbs = self.player.thumbs();
        let i = thumbs.shown.buttons.iter().position(|b| b.label == label);
        let place = thumbs.places.buttons[i.expect("a button")];
        place.expect("a place").center().to_array()
    }

    fn labels(&self) -> Vec<&str> {
        let shown = &self.player.thumbs().shown;
        shown.buttons.iter().map(|b| b.label.as_str()).collect()
    }

    fn held(&self, action: &str) -> bool {
        let action = self.input.find(action).unwrap();
        self.player.thumbs().action(action).is_some()
    }

    fn clicks(&mut self) -> Vec<String> {
        let clicked = |act| match act {
            Act::Fire(Event::UiClicked { id }) => Some(id),
            _ => None,
        };
        self.player
            .take_acts()
            .into_iter()
            .filter_map(clicked)
            .collect()
    }
}

#[test]
fn a_stick_and_a_button_hold_at_once_and_let_go() {
    let mut game = game(&["left arrow", "right arrow", "space"], &[], json!([]));
    let pad = game.player.thumbs().places.sticks[0];
    let right = [pad.center().x + pad.width() * 0.4, pad.center().y];
    let space = game.button("Space");
    game.fingers(&[(1, right), (2, space)]);
    let keys = |game: &Game| {
        let mut keys = game.player.thumbs().keys.clone();
        keys.sort();
        keys
    };
    assert_eq!(keys(&game), ["right arrow", "space"]);
    assert!(game.player.took(1) && game.player.took(2));
    assert_eq!(game.player.landed(), Some(false));
    game.fingers(&[(1, right)]);
    assert_eq!(keys(&game), ["right arrow"]);
    game.fingers(&[]);
    assert!(keys(&game).is_empty());
    // The page's click comes after its finger is up.
    assert!(game.player.took(2));
}

#[test]
fn a_tap_lasts_until_the_game_has_run_on_it() {
    let mut game = game(&["space"], &[], json!([]));
    let space = game.button("Space");
    game.player.fingers(&[(1, space)]);
    game.player.fingers(&[]);
    assert_eq!(game.player.thumbs().keys, ["space"]);
    game.player.ticked();
    assert!(game.player.thumbs().keys.is_empty());
}

#[test]
fn a_games_own_control_holds_its_action_and_replaces_the_automatic_one() {
    let mut game = game(&["q"], &["Jump"], json!([hop()]));
    assert_eq!(game.labels(), ["Q"]);
    game.fingers(&[(1, HOP)]);
    assert!(game.held("Jump") && game.player.thumbs().presses("hop"));
    // Slipping off keeps it, and a pause lets go.
    game.fingers(&[(1, [560., 300.])]);
    assert!(game.held("Jump"));
    game.paused = true;
    game.frame();
    assert!(!game.held("Jump"));
    game.paused = false;
    game.fingers(&[(1, HOP)]);
    assert!(!game.held("Jump"));
    // Hidden, the automatic one is back.
    game.player.screen.get_mut("hop").unwrap().visible = false;
    game.frame();
    assert_eq!(game.labels(), ["Jump", "Q"]);
}

/// How far `id`'s box is from the left, and how solid it is.
fn look(game: &Game, id: &str) -> (f32, f32) {
    let draws = game.player.draws().unwrap();
    let rect = draws.of(id).find_map(|draw| match draw {
        Draw::Rect { at, color, .. } => Some((at.transform[4], color[3])),
        _ => None,
    });
    rect.expect("a box")
}

#[test]
fn a_games_own_stick_pushes_its_knob_and_shows_the_press() {
    let paint = json!({"normal": {"background": "#ffffff"}});
    let mut knob = widget("knob", "Panel", [60., 60.], 40., json!({}));
    knob["widget"]["style"] = paint.clone();
    let more = json!({"touch": {"control": "Stick", "action": "Move"}, "children": [knob]});
    let mut pad = widget("pad", "Panel", PAD, 120., more);
    pad["widget"]["style"] = paint;
    let mut game = game(&[], &["Move"], json!([pad]));
    assert!(game.player.thumbs().shown.sticks.is_empty());
    let (rest, solid) = look(&game, "knob");
    game.fingers(&[(1, PAD)]);
    game.fingers(&[(1, [PAD[0] + 200., PAD[1]])]);
    let action = game.input.find("Move").unwrap();
    let thumb = game.player.thumbs().action(action).unwrap();
    assert_eq!(thumb.over((false, 0., [0.; 2])).2, [1., 0.]);
    let (pushed, faded) = look(&game, "knob");
    // To the rim: 40 of the 120 less the knob's own 40, at two pixels each.
    assert_eq!(pushed - rest, 80.);
    assert!(faded < solid);
    game.fingers(&[]);
    assert_eq!(look(&game, "knob"), (rest, solid));
}

#[test]
fn a_button_of_the_interface_is_clicked_while_a_thumb_steers() {
    let nodes = json!([widget("buy", "Button", BUY, 60., json!({}))]);
    let mut game = game(&["left arrow", "right arrow"], &[], nodes);
    let pad = game.player.thumbs().places.sticks[0].center().to_array();
    game.fingers(&[(1, pad)]);
    game.fingers(&[(1, pad), (2, BUY)]);
    assert_eq!(game.clicks(), ["buy"]);
    // The interface's press, though a script may still read the touch.
    assert!(game.player.took(2));
    assert_eq!(game.player.landed(), Some(true));
    // One resting on the world gives way to a widget, once a press.
    game.fingers(&[(3, WORLD)]);
    assert!(!game.player.took(3));
    game.fingers(&[(3, WORLD), (4, BUY)]);
    game.fingers(&[(3, WORLD), (4, BUY)]);
    assert_eq!(game.clicks(), ["buy"]);
    assert!(!game.player.took(3) && game.player.took(4));
}

#[test]
fn a_drag_on_the_world_turns_a_view_that_can() {
    let mut game = game(&["space"], &["Look"], json!([]));
    game.fingers(&[(1, WORLD)]);
    assert_eq!(game.fingers(&[(1, [410., 295.])]), [20., -10.]);
    let space = game.button("Space");
    game.fingers(&[(2, space)]);
    assert_eq!(game.fingers(&[(2, [space[0] + 9., space[1]])]), [0., 0.]);
}

#[test]
fn a_new_scene_presses_nothing_under_a_finger_already_down() {
    let nodes = json!([widget("buy", "Button", BUY, 60., json!({}))]);
    let mut game = game(&[], &[], json!([]));
    game.fingers(&[(1, BUY)]);
    game.load(nodes);
    game.fingers(&[(1, BUY)]);
    game.fingers(&[(1, [BUY[0] + 1., BUY[1]])]);
    assert!(game.clicks().is_empty());
}

#[test]
fn another_device_or_the_switch_puts_the_automatic_ones_away() {
    let mut game = game(&["q"], &["Jump"], json!([hop()]));
    game.player.set_touch(false);
    game.frame();
    assert!(game.labels().is_empty());
    game.fingers(&[(1, WORLD)]);
    assert_eq!(game.labels(), ["Q"]);
    game.input.touch_controls = false;
    game.frame();
    assert!(game.labels().is_empty());
    game.fingers(&[(1, WORLD), (2, HOP)]);
    assert!(game.held("Jump"));
    game.input.touch_controls = true;
    game.automatic = false;
    game.frame();
    assert!(game.labels().is_empty());
}

#[test]
fn the_mouse_tries_a_games_own_control() {
    let mut game = game(&[], &["Jump"], json!([hop()]));
    game.player.mouse(Some(HOP), true);
    assert!(game.held("Jump"));
    game.player.ticked();
    game.player.mouse(Some(HOP), false);
    assert!(!game.held("Jump"));
}

#[test]
fn a_button_shows_its_picture_or_says_its_name() {
    let mut game = game(&[], &["Jump", "Sprint"], json!([]));
    for action in &mut game.input.actions {
        if action.name == "Jump" {
            action.touch_image = "image-jump".into();
        }
        if action.name == "Sprint" {
            action.touch_image = "image-gone".into();
            action.touch_label = "Run".into();
        }
    }
    game.load(json!([]));
    let items = game.player.controls_paint(|image| image == "image-jump");
    let of = |kind: &str| -> Vec<&Value> {
        let found = items.iter().filter(|item| item[0] == kind);
        found.map(|item| &item[3]).collect()
    };
    assert_eq!(of("i"), ["image-jump"]);
    assert_eq!(of("l"), ["Run"]);
    // In physical pixels, inside the 1600 by 720 view.
    for item in &items {
        let (x, y) = (item[1][4].as_f64().unwrap(), item[1][5].as_f64().unwrap());
        assert!(x > 800. && x < 1600. && y > 300. && y < 720., "{item}");
    }
}

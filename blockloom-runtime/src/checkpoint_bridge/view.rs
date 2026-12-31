use super::*;
use bevy::{
    camera::ScalingMode, input::keyboard::KeyboardInput, sprite::Anchor, window::WindowResolution,
};

#[derive(Resource, Default)]
enum Prompt {
    #[default]
    Play,
    Fork(String),
    Delete(BranchId),
}

pub(super) fn install(app: &mut App) {
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "River post - Checkpoint forks".into(),
                    resolution: WindowResolution::new(1040, 640),
                    ..default()
                }),
                ..default()
            })
            .disable::<bevy::audio::AudioPlugin>(),
    )
    .insert_resource(ClearColor(Color::srgb_u8(29, 30, 32)))
    .init_resource::<Prompt>()
    .add_systems(Startup, open)
    .add_systems(Update, (keys.before(turn), hud.after(turn)));
}

#[derive(Component)]
enum Label {
    Title,
    Origin,
    Turn,
    Saved,
    Status,
    Action,
    Help,
}

fn open(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    commands.spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: 1040.,
                min_height: 640.,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));
    let regular = fonts.add(Font::from_bytes(
        include_bytes!("../../../res/fonts/AtkinsonHyperlegibleNext-Regular.ttf").to_vec(),
    ));
    let bold = fonts.add(Font::from_bytes(
        include_bytes!("../../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf").to_vec(),
    ));
    let text = Color::srgb_u8(235, 236, 240);
    let dim = Color::srgb_u8(185, 190, 202);
    let blue = Color::srgb_u8(130, 195, 255);
    for (y, height) in [(262.5, 115.), (-257.5, 125.)] {
        commands.spawn((
            Sprite::from_color(Color::srgb_u8(29, 30, 32), Vec2::new(1040., height)),
            Transform::from_xyz(0., y, 8.),
        ));
    }
    let left = Anchor::CENTER_LEFT;
    let right = Anchor::CENTER_RIGHT;
    for (label, x, y, anchor, size, color) in [
        (Label::Title, -490., 281., left, 29., text),
        (Label::Origin, -490., 237., left, 19., dim),
        (Label::Turn, 490., 281., right, 22., text),
        (Label::Saved, 490., 237., right, 19., blue),
        (Label::Status, -490., -221., left, 21., text),
        (Label::Action, -490., -259., left, 19., blue),
        (Label::Help, -490., -294., left, 17., dim),
    ] {
        let font = if size >= 21. { &bold } else { &regular };
        commands.spawn((
            label,
            Text2d::new(""),
            TextColor(color),
            TextFont::from_font_size(FontSize::Px(size)).with_font(font.clone()),
            anchor,
            Transform::from_xyz(x, y, 10.),
        ));
    }
}

fn suggestion(game: &Game) -> String {
    let n = game.session.branches().len();
    if n <= 26 {
        char::from(b'A' + n as u8 - 1).to_string()
    } else {
        format!("Branch {}", n + 1)
    }
}

fn keys(
    mut events: MessageReader<KeyboardInput>,
    mut game: ResMut<Game>,
    mut prompt: ResMut<Prompt>,
    mut exit: MessageWriter<AppExit>,
) {
    use KeyCode::*;
    for event in events.read().filter(|e| e.state.is_pressed() && !e.repeat) {
        // Do not carry a second input across a change of branch.
        if game.command.is_some() {
            continue;
        }
        let key = event.key_code;
        game.error = None;
        if key == Escape {
            if matches!(*prompt, Prompt::Play) {
                exit.write(AppExit::Success);
            } else {
                *prompt = Prompt::Play;
            }
            continue;
        }
        match &mut *prompt {
            Prompt::Fork(name) => {
                if key == Enter {
                    let name = if name.is_empty() {
                        suggestion(&game)
                    } else {
                        name.clone()
                    };
                    match game.fork(name) {
                        Ok(c) => game.command = Some(c),
                        Err(e) => game.error = Some(e),
                    }
                    *prompt = Prompt::Play;
                } else if key == Backspace {
                    name.pop();
                } else if let Some(chars) = &event.text {
                    name.extend(
                        chars
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                            .take(16 - name.len()),
                    );
                }
            }
            Prompt::Delete(id) => {
                if key == Enter {
                    game.command = Some(Change::Delete(*id));
                    *prompt = Prompt::Play;
                } else if key == KeyD
                    && let Some(next) = game.other(*id)
                {
                    *id = next;
                }
            }
            Prompt::Play => {
                let active = game.session.active();
                match key {
                    ArrowLeft => game.command = Some(Change::Play(Action::Left)),
                    ArrowRight => game.command = Some(Change::Play(Action::Right)),
                    KeyX => game.command = Some(Change::Play(Action::Break)),
                    KeyS => game.command = Some(Change::Save),
                    KeyF if game.bookmark.is_some() => *prompt = Prompt::Fork(String::new()),
                    KeyF => game.error = Some("No checkpoint: press S to save one first".into()),
                    BracketLeft | BracketRight => {
                        let cuts = &active.checkpoints;
                        if let Some(i) = cuts.iter().position(|c| Some(c.turn) == game.bookmark) {
                            let step = if key == BracketLeft {
                                cuts.len() - 1
                            } else {
                                1
                            };
                            game.bookmark = Some(cuts[(i + step) % cuts.len()].turn);
                        }
                    }
                    Tab | KeyD => match game.other(active.id) {
                        Some(next) if key == Tab => game.command = Some(Change::Select(next)),
                        Some(next) => *prompt = Prompt::Delete(next),
                        None => {
                            game.error =
                                Some("Only one branch: save and fork to create another".into())
                        }
                    },
                    _ => {}
                }
            }
        }
    }
}

fn hud(game: Res<Game>, prompt: Res<Prompt>, mut labels: Query<(&Label, &mut Text2d)>) {
    if !game.is_changed() && !prompt.is_changed() {
        return;
    }
    let s = &game.session;
    let active = s.active();
    let room = &s.head().state;
    let describe = |id: BranchId| {
        let b = &s.branches()[id.number() as usize - 1];
        let status = if b.head().is_none() { " (deleted)" } else { "" };
        format!("{}  #{}{status}", b.name, id.number())
    };
    for (label, mut text) in &mut labels {
        text.0 = match label {
            Label::Title => format!("River post    /    {}", describe(active.id)),
            Label::Origin => match active.origin {
                Origin::Root => "Original branch".into(),
                Origin::Fork(p) => format!("Forked from {} at turn {}", describe(p.branch), p.turn),
            },
            Label::Turn => format!("Turn {}      Coins {}", s.head().turn, room.coins),
            Label::Saved => match game.bookmark {
                None => "No checkpoint".into(),
                Some(turn) => format!("Fork point    Turn {turn}"),
            },
            Label::Status => match room.route {
                Route::Waiting => "Bridge intact. Cut the ropes at the west post or cross to dispatch the cart.".into(),
                Route::Diverted(_) => "Bridge out. The cart returned to the west depot. You earned one coin.".into(),
                Route::Delivered(_) => "Delivery complete. The cart reached the east lodge. You earned three coins.".into(),
            },
            Label::Action => match &*prompt {
                Prompt::Fork(name) => format!("Fork as {}    /    Type a name or press Enter to accept. Esc cancels.",
                    if name.is_empty() { suggestion(&game) } else { name.clone() }),
                Prompt::Delete(id) => format!("Delete {}?    D chooses another, Enter confirms, Esc cancels.", describe(*id)),
                Prompt::Play => if let Some(message) = &game.error {
                    message.chars().take(100).collect()
                } else if game.bookmark.is_none() && room.route == Route::Waiting {
                    "Press S to save here, then F to fork. Each move saves to the active branch.".into()
                } else if let Some(next) = game.other(active.id) {
                    format!("Tab switches to {}. Each move saves to the active branch.", describe(next))
                } else {
                    "Press F to fork the saved turn. The original stays here.".into()
                },
            },
            Label::Help => "Left / Right   Walk       X   Cut       S   Save point       [ ]   Pick point       F   Fork       Tab   Switch       D   Delete       Esc   Quit".into(),
        };
    }
}

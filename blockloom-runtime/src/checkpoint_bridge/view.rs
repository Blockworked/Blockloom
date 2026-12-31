use super::*;
use bevy::{
    camera::ScalingMode, input::keyboard::KeyboardInput, sprite::Anchor, window::WindowResolution,
};

#[derive(Resource, Default)]
pub(super) enum Prompt {
    #[default]
    Play,
    Fork(String),
    Delete(BranchId),
    Travel(BranchId),
    Bind,
}

pub(super) fn install<S: Stage>(app: &mut App, name: &str) {
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: format!("{name} - Checkpoint forks"),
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
    .add_systems(Update, keys::<S>.before(launch::fence::<S>));
    if S::SCENE {
        app.add_systems(Update, scene::hud.after(scene::turn));
    } else {
        app.add_systems(Update, hud.after(turn));
    }
}

#[derive(Component)]
pub(super) enum Label {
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

pub(super) fn suggestion<S: Stage>(game: &Game<S>) -> String {
    let n = game.session.branches().len();
    if n <= 26 {
        char::from(b'A' + n as u8 - 1).to_string()
    } else {
        format!("Branch {}", n + 1)
    }
}

fn confirm_binding<S: Stage>(game: &mut Game<S>, prompt: &mut Prompt) {
    match game.session.check_bind() {
        Ok(()) => *prompt = Prompt::Bind,
        Err(e) => game.error = Some(e),
    }
}

fn keys<S: Stage>(
    mut events: MessageReader<KeyboardInput>,
    mut game: ResMut<Game<S>>,
    mut prompt: ResMut<Prompt>,
    mut exit: MessageWriter<AppExit>,
) {
    use KeyCode::*;
    let mut changed_view = false;
    for event in events.read().filter(|e| e.state.is_pressed() && !e.repeat) {
        // Do not carry a second input across a change of branch.
        if game.command.is_some() || changed_view {
            continue;
        }
        let key = event.key_code;
        game.error = None;
        if key == Escape && game.archive.is_some() {
            game.queue("close");
            changed_view = true;
            continue;
        }
        if key == Escape {
            changed_view = true;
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
            Prompt::Bind if key == Enter => {
                game.queue("bind");
                *prompt = Prompt::Play;
            }
            Prompt::Bind => {}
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
            Prompt::Travel(id) => {
                if key == Enter {
                    game.command = game.depart(*id).ok();
                    *prompt = Prompt::Play;
                } else if key == KeyT
                    && let Some(next) = game.other(*id)
                {
                    *id = next;
                }
            }
            Prompt::Play => {
                if let Some(cmd) = event
                    .text
                    .as_deref()
                    .and_then(|key| game.bindings.get(key))
                    .cloned()
                {
                    changed_view = true;
                    if let Some(command) = cmd.command()
                        && let Err(error) = game.allow_input(command)
                    {
                        game.error = Some(error);
                    } else if cmd.command() == Some("bind") && game.archive.is_none() {
                        confirm_binding(&mut game, &mut prompt);
                    } else if cmd.command() == Some("delete") && game.archive.is_none() {
                        if let Some(next) = game.other(game.session.active().id) {
                            *prompt = Prompt::Delete(next);
                        } else {
                            game.error = Some("Only one branch: save and fork first".into());
                        }
                    } else {
                        match game.bound(event.text.as_deref().unwrap_or_default(), cmd) {
                            Ok(change) => game.command = change,
                            Err(message) => game.error = Some(message),
                        }
                    }
                    continue;
                }
                if game.archive.is_some() {
                    match key {
                        KeyH => {
                            changed_view = true;
                            game.queue("archive");
                        }
                        KeyI => game.queue("import"),
                        _ => game.error = Some("Read-only recording: press Esc to return".into()),
                    }
                    continue;
                }
                let active = game.session.active();
                match key {
                    KeyF | Tab | KeyD if game.session.custody().bound() => {
                        game.error = game
                            .allow_input(if key == KeyF { "fork" } else { "switch" })
                            .err();
                    }
                    KeyN | KeyC | KeyP | KeyT | KeyX | ArrowLeft | ArrowRight if S::SCENE => {}
                    KeyH => {
                        changed_view = true;
                        game.queue("archive");
                    }
                    KeyI => {
                        changed_view = true;
                        game.queue("evidence");
                    }
                    KeyN => game.queue("advance"),
                    KeyC => game.queue("cancel"),
                    KeyP => game.queue("spend"),
                    KeyT if !game.session.travel_enabled() => {
                        game.error = Some("Travel disabled: enable travel in Checkpoints".into());
                    }
                    KeyT => {
                        let s = &game.session;
                        match s.custody().phase() {
                            Phase::Unbound => {
                                changed_view = true;
                                confirm_binding(&mut game, &mut prompt);
                            }
                            Phase::Transit => game.queue("ready"),
                            Phase::Ready if !s.ready() => game.queue("ready"),
                            Phase::Ready => game.queue("activate"),
                            Phase::Activated => game.queue("acknowledge"),
                            Phase::Controlled if !s.controlled() => game.queue("acknowledge"),
                            Phase::Controlled => {
                                if let Some(next) = game.other(active.id) {
                                    *prompt = Prompt::Travel(next);
                                }
                            }
                        }
                    }
                    ArrowLeft => game.command = Some(Change::Play(Action::Left)),
                    ArrowRight => game.command = Some(Change::Play(Action::Right)),
                    KeyX => game.command = Some(Change::Play(Action::Break)),
                    KeyS => game.command = Some(Change::Save),
                    KeyF if game.bookmark.is_some() => *prompt = Prompt::Fork(String::new()),
                    KeyF => game.error = Some("No checkpoint: press S to save one first".into()),
                    BracketLeft => game.queue("previous_point"),
                    BracketRight => game.queue("next_point"),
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
    let room = game.display();
    let describe = |id: BranchId| {
        let b = &s.branches()[id.number() as usize - 1];
        let status = if b.head().is_none() { " (deleted)" } else { "" };
        format!(
            "{}  #{}{status}",
            b.name.chars().take(16).collect::<String>(),
            id.number()
        )
    };
    let trip = s.custody();
    let may_import = game.archive.is_some_and(|r| {
        r.access == Access::Import
            && s.access() == Access::Import
            && r.point.branch != active.id
            && s.observation().is_none()
    });
    let archive_key = if s.access() == Access::Closed {
        ""
    } else {
        "H  Archive    "
    };
    let note_key = if s.observation().is_some() {
        "I  Note    "
    } else {
        ""
    };
    let travel_key = if s.travel_enabled() {
        "T  Travel    "
    } else {
        ""
    };
    let spend_key = if s.spendable() { "P  Spend    " } else { "" };
    let tick_key = if room.supply.as_ref().is_some_and(|stock| stock.tick() < 6) {
        "N  Tick    "
    } else {
        ""
    };
    let title = if room.supply.is_some() {
        "Supply route"
    } else {
        "River post"
    };
    let route = match room.route {
        Route::Waiting if room.supply.as_ref().is_some_and(|s| s.stock() == 5) => {
            "The depot is full. Cross to dispatch the cart or cut the ropes at the west post."
        }
        Route::Waiting if room.supply.is_some() => {
            "Stock the depot with five crates, then cross to dispatch the cart. N advances time."
        }
        Route::Delivered(_) if room.supply.as_ref().is_some_and(|s| s.stock() == 5) => {
            "Supply run complete. The depot is full and the cart reached the east lodge."
        }
        Route::Delivered(_) if room.supply.is_some() => {
            "The cart reached the lodge. Press N to finish stocking the depot."
        }
        Route::Waiting => {
            "Bridge intact. Cut the ropes at the west post or cross to dispatch the cart."
        }
        Route::Diverted(_) => "Bridge out. The cart returned west. Salvage paid one coin.",
        Route::Delivered(_) => {
            "Delivery complete. The cart reached the east lodge. Delivery paid three coins."
        }
    };
    let hint = match &*prompt {
        Prompt::Fork(name) => format!(
            "Fork as {}    /    Type a name or press Enter to accept. Esc cancels.",
            if name.is_empty() {
                suggestion(&game)
            } else {
                name.clone()
            }
        ),
        Prompt::Delete(id) => format!(
            "Delete {}?    D chooses another, Enter confirms, Esc cancels.",
            describe(*id)
        ),
        Prompt::Bind => {
            "Binding permanently disables forks, switching and deletion. Enter binds, Esc cancels."
                .into()
        }
        Prompt::Travel(id) => format!(
            "Depart for {}?    T chooses another, Enter confirms, Esc cancels.",
            describe(*id)
        ),
        Prompt::Play => {
            if let Some(message) = &game.error {
                message.chars().take(97).collect()
            } else if game.archive.is_some() {
                format!(
                    "Read only. Live branch {} is stopped. No sound or actions play here.",
                    describe(active.id)
                )
            } else if trip.bound() && !s.travel_enabled() {
                "Courier locked. Restore travel permission in Checkpoints to continue this family."
                    .into()
            } else if trip.bound() {
                match trip.phase() {
                    Phase::Transit => {
                        "Courier in transit. T checks the destination. C cancels.".into()
                    }
                    Phase::Ready if !s.ready() => {
                        "Reopened in transit. T checks the landing again. C cancels.".into()
                    }
                    Phase::Ready => {
                        "Landing ready. T activates the courier there. C cancels.".into()
                    }
                    _ if !s.controlled() => {
                        "Controls locked. T acknowledges this installation.".into()
                    }
                    _ if trip.spent() => {
                        let spent = trip.spent_at().unwrap();
                        format!(
                            "Ticket spent on #{} at turn {}. T chooses a destination.",
                            spent.point.branch.number(),
                            spent.point.turn
                        )
                    }
                    _ => "One portable ticket. P spends it here. T chooses a destination.".into(),
                }
            } else if let Some(note) = s.observation() {
                let decision = game
                    .bindings
                    .iter()
                    .find_map(|(key, input)| {
                        matches!(input, Binding::Decision { .. })
                            .then(|| format!(" {} applies the rule.", key.to_ascii_uppercase()))
                    })
                    .unwrap_or_default();
                let state = s.inspect(note.source).expect("authorized witness");
                format!(
                    "Note from #{} turn {}, event {}: the bridge was {}. Press I to review.{}",
                    note.source.point.branch.number(),
                    note.source.point.turn,
                    note.source.id.sequence,
                    if state.broken { "broken" } else { "intact" },
                    decision
                )
            } else if game.bookmark.is_none() && room.route == Route::Waiting {
                "Press S to save here, then F to fork. Each move saves to the active branch.".into()
            } else if let Some(next) = game.other(active.id) {
                format!(
                    "Tab switches to {}.{}",
                    describe(next),
                    if s.travel_enabled() {
                        " Press T to set up travel."
                    } else {
                        ""
                    }
                )
            } else {
                "Press F to fork the saved turn. The original stays here.".into()
            }
        }
    };
    for (label, mut text) in &mut labels {
        text.0 = match label {
            Label::Title => match game.archive {
                Some(r) => format!("Archive    /    {}", describe(r.point.branch)),
                None => format!("{title}    /    {}", describe(active.id)),
            },
            Label::Origin => match game.archive {
                Some(r) => format!(
                    "Recording {}{}    /    Live #{}",
                    r.id.sequence,
                    room.effect().map_or(String::new(), |e| format!(
                        "    /    Cart event {}",
                        e.id.sequence
                    )),
                    active.id.number()
                ),
                None => match active.origin {
                    Origin::Root => "Original branch".into(),
                    Origin::Fork(p) => {
                        format!("Forked from {} at turn {}", describe(p.branch), p.turn)
                    }
                },
            },
            Label::Turn if room.supply.is_some() && game.archive.is_none() => format!(
                "Turn {}     Coins {}     Point {}",
                s.head().turn,
                room.coins,
                game.bookmark
                    .map_or_else(|| "none".into(), |t| t.to_string())
            ),
            Label::Turn => format!(
                "Turn {}      Coins {}",
                game.archive.map_or(s.head().turn, |r| r.point.turn),
                room.coins
            ),
            Label::Saved if room.supply.is_some() => room.supply.as_ref().unwrap().status(),
            Label::Saved if game.archive.is_some() => "Read only".into(),
            Label::Saved => match game.bookmark {
                None => "No checkpoint".into(),
                Some(turn) => format!("Fork point    Turn {turn}"),
            },
            Label::Status if matches!(*prompt, Prompt::Bind) => {
                "Bind one courier and one portable ticket to these branches?".into()
            }
            Label::Status if trip.destination().is_some() => format!(
                "Destination reserved    /    {}",
                describe(trip.destination().unwrap().branch)
            ),
            Label::Status => route.into(),
            Label::Action => hint.clone(),
            Label::Help if matches!(*prompt, Prompt::Bind) => {
                "Travel will be the only way to change branches.".into()
            }
            Label::Help if may_import => {
                "H   Next recording       I   Import observation       Esc   Return to live room"
                    .into()
            }
            Label::Help if game.archive.is_some() => {
                "H   Next recording       Esc   Return to live room".into()
            }
            Label::Help if trip.bound() && !s.controlled() => {
                "Esc  Quit and keep this transfer".into()
            }
            Label::Help if trip.bound() => format!(
                "Arrows  Walk    X  Cut    S  Save    {archive_key}{note_key}{travel_key}{spend_key}{tick_key}Esc  Quit"
            ),
            Label::Help => format!(
                "Arrows  Walk    X  Cut    S  Save    [ ]  Point    F  Fork    Tab  Switch    {archive_key}{note_key}{travel_key}D  Delete    {tick_key}Esc  Quit"
            ),
        };
    }
}

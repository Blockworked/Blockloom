use super::*;
use bevy::sprite::Anchor;

const TEXT: Color = Color::srgb_u8(235, 236, 240);
const DIM: Color = Color::srgb_u8(179, 184, 196);

#[derive(Component, Copy, Clone)]
pub(super) enum Label {
    Player(usize),
    Score(usize),
    Goal,
    Move,
    Dash,
    Instructions,
    Motion,
    Mode,
    Status,
    Tick,
    Result,
}

#[derive(Component)]
pub(super) enum Bar {
    Energy(usize),
    Backdrop,
}

pub(super) fn open(commands: &mut Commands, font: Handle<Font>, runners: [Handle<Image>; 2]) {
    let label = |text: &str, size, colour, x, y, anchor| {
        (
            Text2d::new(text),
            TextFont {
                font: font.clone().into(),
                font_size: FontSize::Px(size),
                ..default()
            },
            TextColor(colour),
            TextLayout::justify(Justify::Center),
            anchor,
            Transform::from_xyz(x, y, 10.),
        )
    };
    let (left, middle, right) = (Anchor::CENTER_LEFT, Anchor::CENTER, Anchor::CENTER_RIGHT);
    for (i, avatar) in runners.into_iter().enumerate() {
        let (side, anchor) = if i == 0 { (-1., left) } else { (1., right) };
        commands.spawn((
            sprite(avatar, Vec2::splat(50.)),
            Transform::from_xyz(side * 478., 346., 1.),
        ));
        commands.spawn((
            Label::Player(i),
            label("", 23., TEAM[i], side * 432., 358., anchor),
        ));
        commands.spawn((
            Label::Score(i),
            label("", 36., TEXT, side * 246., 346., middle),
        ));
        commands.spawn(label("Dash", 17., DIM, side * 432., 330., anchor));
        let at = Transform::from_xyz(side * 329., 330., 1.);
        commands.spawn((
            Sprite::from_color(Color::srgb_u8(67, 71, 81), Vec2::new(102., 7.)),
            at,
        ));
        commands.spawn((
            Bar::Energy(i),
            Sprite::from_color(TEAM[i], Vec2::new(102., 7.)),
        ));
    }
    commands.spawn(label("Star ferry", 27., TEXT, 0., 358., middle));
    commands.spawn((Label::Goal, label("", 20., DIM, 0., 330., middle)));

    commands.spawn((Label::Move, label("", 20., TEXT, -504., -329., left)));
    commands.spawn((Label::Dash, label("", 20., TEXT, -165., -329., middle)));
    commands.spawn((
        Label::Instructions,
        label("", 20., TEXT, 101., -329., middle),
    ));
    commands.spawn((Label::Motion, label("", 20., TEXT, 504., -329., right)));

    commands.spawn((Label::Mode, label("", 17., DIM, -504., -361., left)));
    commands.spawn((
        Label::Status,
        label("", 17., DIM, 0., -362., middle),
        bevy::text::TextBounds::from(Vec2::new(570., 22.)),
    ));
    commands.spawn((Label::Tick, label("", 17., DIM, 504., -361., right)));

    commands.spawn((
        Bar::Backdrop,
        Sprite::from_color(
            Color::srgb_u8(29, 30, 32).with_alpha(0.97),
            Vec2::new(600., 84.),
        ),
        Transform::from_xyz(0., 0., 9.),
    ));
    commands.spawn((Label::Result, label("", 29., TEXT, 0., 0., middle)));
}

pub(super) fn update(
    game: Res<MatchView>,
    controls: Res<Controls>,
    #[cfg(unix)] shared: Option<Res<shared::SharedKeys>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut text: Query<(&Label, &mut Text2d)>,
    mut bars: Query<(&Bar, &mut Transform, &mut Visibility)>,
) {
    #[cfg(unix)]
    let split = shared.is_some();
    #[cfg(not(unix))]
    let split = false;
    let title = match game.seat {
        Some(0) => "Star ferry - Player 1",
        Some(1) => "Star ferry - Player 2",
        _ => "Star ferry",
    };
    if let Ok(mut window) = windows.single_mut()
        && window.title != title
    {
        window.title = title.into();
    }
    let s = &game.confirmed;
    let team = game.arena.cooperative;
    let total = u16::from(s.score[0]) + u16::from(s.score[1]);
    let target = game.arena.target;
    let stars = if target == 1 { "star" } else { "stars" };
    for (kind, mut value) in &mut text {
        let next = match *kind {
            Label::Player(i) => {
                let you = if game.seat == Some(i) { " (you)" } else { "" };
                format!("Player {}{you}", i + 1)
            }
            Label::Score(i) => s.score[i].to_string(),
            Label::Goal if team => {
                format!("Round {}     Together {total} / {target} {stars}", s.round)
            }
            Label::Goal => format!("Round {}     First to {target} {stars}", s.round),
            Label::Move if split => match game.seat {
                Some(0) => "WASD to move".into(),
                Some(1) => "Arrows to move".into(),
                _ => "P1 uses WASD + Space".into(),
            },
            Label::Move => "WASD or arrows to move".into(),
            Label::Dash if split && game.seat == Some(1) => "Enter to dash".into(),
            Label::Dash if split && game.seat.is_none() => "P2 uses arrows + Enter".into(),
            Label::Dash => "Space to dash".into(),
            Label::Instructions if s.intermission > 0 => String::new(),
            Label::Instructions if controls.release_hint => "Release keys to move".into(),
            Label::Instructions
                if game.seat.is_some_and(|i| {
                    s.position[i] == s.star && s.collector.is_none_or(|p| p as usize == i)
                }) =>
            {
                "Step off and back to collect".into()
            }
            Label::Instructions if team => match s.collector {
                Some(i) if game.seat == Some(i as usize) => "Your turn to collect".into(),
                Some(i) => format!("Player {} collects next", i + 1),
                None => "Take turns collecting stars".into(),
            },
            Label::Instructions => "Rings link the tracks".into(),
            Label::Motion if controls.reduced_motion => "M for full motion".into(),
            Label::Motion => "M for less motion".into(),
            Label::Mode if game.rollback => "Rollback".into(),
            Label::Mode => "Confirmed moves".into(),
            Label::Status
                if game.arena.has_pads() && game.seat.is_some() && s.intermission == 0 =>
            {
                if let Some(pair) = s.sluice {
                    let [source, tank] = pair.water();
                    let hint = if game.arena.open(s) {
                        "Gates open. Cross now."
                    } else {
                        "Hold a green pad to pump."
                    };
                    format!(
                        "{hint}   Water {tank}/{}   Opens at {}",
                        source + tank,
                        game.arena.sluice_ticks
                    )
                } else if !game.arena.open(s) {
                    "Stand on a green pad to open the striped gates.".into()
                } else if game.seat.is_some_and(|i| {
                    let cell = s.position[i];
                    game.arena.rows[cell.y as usize].as_bytes()[cell.x as usize] == b'+'
                }) {
                    "Gates open. Your partner can cross or hold another pad.".into()
                } else {
                    "Gates open. Cross now or hold a pad for your partner.".into()
                }
            }
            Label::Status => game.status.clone(),
            Label::Tick => format!("Confirmed tick {}", s.tick),
            Label::Result if s.intermission == 0 => String::new(),
            Label::Result => {
                let winner = if team {
                    "Team wins!".into()
                } else {
                    format!("Player {} wins!", if s.score[0] >= target { 1 } else { 2 })
                };
                format!("{winner}     Next round in {}", s.intermission.div_ceil(60))
            }
        };
        if value.0 != next {
            value.0 = next;
        }
    }

    for (bar, mut pose, mut visible) in &mut bars {
        match *bar {
            Bar::Backdrop => {
                visible.set_if_neq(if s.intermission == 0 {
                    Visibility::Hidden
                } else {
                    Visibility::Visible
                });
            }
            Bar::Energy(i) => {
                let charge = 1. - (s.dash[i] as f32 / 90.).min(1.);
                let x = [-329., 329.][i] - 51. * (1. - charge);
                pose.set_if_neq(
                    Transform::from_xyz(x, 330., 2.).with_scale(Vec3::new(charge, 1., 1.)),
                );
            }
        }
    }
}

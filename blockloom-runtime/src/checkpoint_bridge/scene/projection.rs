use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use view::{Label, Prompt};

#[derive(Component)]
pub(crate) struct Layer;

struct Shape {
    actor: String,
    name: String,
    past: bool,
    pose: Transform,
    sprite: Sprite,
}

#[derive(Resource)]
pub(crate) struct Layout {
    title: String,
    shapes: Vec<(Entity, Shape)>,
    input: Entity,
}

fn disc() -> Image {
    let side = 256;
    let mut pixels = Vec::with_capacity(4 * side * side);
    for row in 0..side {
        for col in 0..side {
            let d = (row as f32 - 127.5).hypot(col as f32 - 127.5);
            pixels.extend([255, 255, 255, ((128.0 - d).clamp(0., 1.) * 255.) as u8]);
        }
    }
    Image::new(
        Extent3d {
            width: side as u32,
            height: side as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn tint(look: &Look) -> Color {
    Srgba::hex(&look.color)
        .expect("validated actor color")
        .into()
}

impl Shape {
    fn appearance(&self, game: &Game<State>) -> (Color, Visibility) {
        let look = if self.past {
            &game.display().looks[&self.actor]
        } else {
            &game.session.head().state.looks[&self.actor]
        };
        let visible = self.past == game.archive.is_some() && look.visible && !game.revoked;
        (
            tint(look),
            if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
        )
    }
}

pub(crate) fn install(app: &mut App, session: Session<State>, project: &Project) {
    let game = Game::new(session);
    let mut actors: Vec<_> = project.actors.iter().collect();
    actors.sort_by_key(|a| a.components.layer());
    let circle = app
        .world_mut()
        .get_resource_mut::<Assets<Image>>()
        .map(|mut images| images.add(disc()));
    let mut shapes = Vec::new();
    for (i, actor) in actors.into_iter().enumerate() {
        let place = actor.placement();
        let pose = Transform::from_xyz(place.position[0], place.position[1], i as f32 / 16.)
            .with_rotation(Quat::from_rotation_z(place.rotation[2].to_radians()))
            .with_scale(Vec3::from_array(place.scale3()));
        let sprite = match actor.visual().expect("validated shape") {
            Visual::Rect { size, .. } => Sprite::from_color(Color::WHITE, Vec2::from_array(*size)),
            Visual::Circle { radius, .. } => Sprite {
                image: circle.clone().unwrap_or_default(),
                custom_size: Some(Vec2::splat(2. * radius)),
                ..default()
            },
            _ => unreachable!("validated scene"),
        };
        for past in [false, true] {
            let shape = Shape {
                actor: actor.id.clone(),
                name: actor.name.clone(),
                past,
                pose,
                sprite: sprite.clone(),
            };
            let (color, visibility) = shape.appearance(&game);
            let mut image = sprite.clone();
            image.color = color;
            let mut entity = app.world_mut().spawn((Layer, pose, image, visibility));
            if !past {
                entity.insert(ActorId(actor.id.clone()));
            }
            shapes.push((entity.id(), shape));
        }
    }
    let input = app.world_mut().spawn(Control(game.grant())).id();
    app.insert_resource(game)
        .insert_resource(Layout {
            title: project.name.chars().take(24).collect(),
            shapes,
            input,
        })
        .init_resource::<PendingEffects>()
        .add_systems(Update, (launch::fence::<State>, turn).chain())
        .add_systems(Last, launch::fence::<State>);
}

pub(crate) fn turn(
    mut game: ResMut<Game<State>>,
    layout: Res<Layout>,
    effects: Res<PendingEffects>,
    source: Option<Res<launch::Source>>,
    raw: Query<&ActorId>,
    mut controls: Query<(Entity, &mut Control)>,
    mut sprites: Query<
        (Option<&ActorId>, &Transform, &mut Sprite, &mut Visibility),
        (With<Layer>, Without<ChildOf>),
    >,
) {
    if !game.is_changed() || game.revoked {
        return;
    }
    let invalid = !effects.0.is_empty()
        || !controls.single().is_ok_and(|(entity, control)| {
            entity == layout.input && (game.command.is_none() || control.0 == game.grant())
        })
        || raw.iter().count() * 2 != layout.shapes.len()
        || sprites.iter().count() != layout.shapes.len()
        || layout.shapes.iter().any(|(entity, shape)| {
            let Ok((id, pose, sprite, visible)) = sprites.get(*entity) else {
                return true;
            };
            let expected = (!shape.past).then_some(&shape.actor);
            id.map(|a| &a.0) != expected
                || *pose != shape.pose
                || sprite.image != shape.sprite.image
                || sprite.custom_size != shape.sprite.custom_size
                || (game.command.is_some() && (sprite.color, *visible) != shape.appearance(&game))
        });
    if invalid {
        game.command = None;
        game.error = Some("Scene not settled: clear pending effects and restore the actors".into());
        game.archive = None;
    } else if let Some(change) = game.command.take() {
        game.error = game.admit(change, source.as_deref()).err();
    }
    for (entity, mut control) in &mut controls {
        control.0 = if entity == layout.input && !invalid {
            game.grant()
        } else {
            None
        };
    }
    for (entity, shape) in &layout.shapes {
        if let Ok((_, _, mut sprite, mut visibility)) = sprites.get_mut(*entity) {
            (sprite.color, *visibility) = shape.appearance(&game);
        }
    }
}

fn shortcuts(game: &Game<State>, layout: &Layout) -> String {
    let mut items: Vec<_> = choices(game)
        .into_iter()
        .map(|(key, line)| format!("{}   {line}", key.to_ascii_uppercase()))
        .collect();
    for (key, input) in &game.bindings {
        let label = match input {
            Binding::Command(cmd) => cmd.replace('_', " "),
            Binding::Scene(Input::Say(_)) => "Talk".into(),
            Binding::Scene(Input::Paint(edits)) => {
                let (verb, id) = match edits.last().expect("one edit per handler") {
                    Edit::Visible { id, visible } => (if *visible { "Show" } else { "Hide" }, id),
                    Edit::Color { id, .. } => ("Color", id),
                };
                let name = &layout
                    .shapes
                    .iter()
                    .find(|(_, s)| s.actor == *id)
                    .unwrap()
                    .1
                    .name;
                let more = if edits.len() > 1 {
                    format!(" +{}", edits.len() - 1)
                } else {
                    String::new()
                };
                format!("{verb} {name}{more}")
            }
            _ => continue,
        };
        items.push(format!("{}   {label}", key.to_ascii_uppercase()));
    }
    let text = items.join("       ");
    if text.chars().count() > 88 {
        format!("{}...", text.chars().take(85).collect::<String>())
    } else {
        text
    }
}

pub(crate) fn hud(
    game: Res<Game<State>>,
    layout: Res<Layout>,
    prompt: Res<Prompt>,
    mut labels: Query<(&Label, &mut Text2d)>,
) {
    if game.revoked || (!game.is_changed() && !prompt.is_changed()) {
        return;
    }
    let session = &game.session;
    let live = session.active();
    let describe = |id: BranchId| {
        let b = &session.branches()[id.number() as usize - 1];
        let end = if b.head().is_none() { " (deleted)" } else { "" };
        format!(
            "{} #{}{end}",
            b.name.chars().take(16).collect::<String>(),
            id.number()
        )
    };
    let may_import = game.archive.is_some_and(|r| {
        r.access == Access::Import
            && session.access() == Access::Import
            && r.point.branch != live.id
            && session.observation().is_none()
    });
    for (label, mut text) in &mut labels {
        text.0 = match label {
            Label::Title => match game.archive {
                Some(r) => format!("Archive    /    {}", describe(r.point.branch)),
                None => format!("{}    /    {}", layout.title, describe(live.id)),
            },
            Label::Origin => match game.archive {
                Some(r) => format!(
                    "Recording {}    /    Live {} is stopped",
                    r.id.sequence,
                    describe(live.id)
                ),
                None => match live.origin {
                    Origin::Root => "Original branch".into(),
                    Origin::Fork(p) => {
                        format!("Forked from {} at turn {}", describe(p.branch), p.turn)
                    }
                },
            },
            Label::Turn => format!(
                "Turn {}",
                game.archive.map_or(session.head().turn, |r| r.point.turn)
            ),
            Label::Saved if game.archive.is_some() => "Read only".into(),
            Label::Saved => game.bookmark.map_or_else(
                || "No checkpoint".into(),
                |t| format!("Fork point    Turn {t}"),
            ),
            Label::Status => match &*prompt {
                Prompt::Fork(name) => format!(
                    "Fork as {}    /    Type a name or press Enter to accept. Esc cancels.",
                    if name.is_empty() {
                        view::suggestion(&game)
                    } else {
                        name.clone()
                    }
                ),
                Prompt::Delete(id) => format!(
                    "Delete {}?    D chooses another, Enter confirms, Esc cancels.",
                    describe(*id)
                ),
                _ if game.error.is_some() => {
                    game.error.as_deref().unwrap().chars().take(94).collect()
                }
                _ if game.archive.is_some() => {
                    "Read only. Return to play or choose another recording.".into()
                }
                _ => game
                    .display()
                    .dialogue(&game)
                    .unwrap_or("Choose an action or save a checkpoint.")
                    .into(),
            },
            Label::Action if may_import => "I   Import observation into the live branch".into(),
            Label::Action if game.archive.is_some() => {
                "This recording can only be viewed here.".into()
            }
            Label::Action => shortcuts(&game, &layout),
            Label::Help if game.archive.is_some() => {
                "H   Next recording       Esc   Return to live branch".into()
            }
            Label::Help => {
                let history = match session.observation() {
                    Some(note) => format!(
                        "H  Archive     I  Note from #{} turn {}, event {}",
                        note.source.point.branch.number(),
                        note.source.point.turn,
                        note.source.id.sequence
                    ),
                    None if session.access() != Access::Closed => "H  Archive".into(),
                    _ => String::new(),
                };
                format!(
                    "S  Save     F  Fork     [ ]  Point     Tab  Switch     D  Delete     {history}     Esc  Quit"
                )
            }
        };
    }
}

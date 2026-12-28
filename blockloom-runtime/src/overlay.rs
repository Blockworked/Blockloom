//! Screen-space UI layered over the running world: the status corner, each
//! actor's speech bubble projected through the world camera, and the
//! interface a game builds out of blocks.
//!
//! The id map and the rules that go with it live in `crate::ui`; this is the
//! Bevy half - what each element is drawn as, and where it sits.

use crate::bridge;
use crate::engine::{ActorId, Dimension, Engine, PendingEffects};
use crate::model::ModelChild;
use crate::ui::{UiElementText, UiManager, UiRoot, UiSliderFill, UiToggleLamp};
use crate::world::{self, WorldCamera};
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use bevy::sprite::{BorderRect, TextureSlicer};
use bevy::ui::widget::NodeImageMode;

use blockloom_core::ui::{UiKind, UiPaint, UiTheme};
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use std::collections::HashSet;

#[derive(Component)]
pub struct UiRadialSegment(pub String, pub f32);

#[derive(Component)]
pub struct OverlayText;

#[derive(Component)]
pub(crate) struct SpeechBubble {
    actor: String,
}

#[derive(Component)]
pub(crate) struct SpeechBubbleText {
    actor: String,
}

pub fn update_status(
    mut commands: Commands,
    engine: NonSend<Engine>,
    mut fonts: ResMut<Assets<Font>>,
    mut overlay: Query<(Entity, &mut Text), With<OverlayText>>,
) {
    let Some(message) = engine.plugins.start_error.as_deref() else {
        if let Ok((entity, _)) = overlay.single_mut() {
            commands.entity(entity).despawn();
        }
        return;
    };
    if let Ok((_, mut text)) = overlay.single_mut() {
        if text.0 != message {
            text.0 = message.into();
        }
        return;
    }
    let face = include_bytes!("../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf");
    let font = fonts.add(Font::from_bytes(face.to_vec()));
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(10.0),
            left: Val::Px(12.0),
            max_width: Val::Percent(85.0),
            padding: UiRect::axes(Val::Px(12.), Val::Px(8.)),
            border_radius: BorderRadius::all(Val::Px(6.)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.09, 0.12, 0.16, 0.97)),
        GlobalZIndex(9100),
        Text::new(message),
        TextFont::from_font_size(FontSize::Px(16.)).with_font(font),
        TextColor(Color::WHITE),
        OverlayText,
    ));
}

// Project the mesh box onto world Y, including rotation and nonuniform scale.
fn mesh_top(bounds: &Aabb, transform: &GlobalTransform) -> f32 {
    let pose = transform.affine();
    let center = pose.transform_point3a(bounds.center);
    center.y + pose.matrix3.row(1).abs().dot(bounds.half_extents)
}

#[test]
fn model_speech_clears_a_rotated_mesh_with_an_offset_origin() {
    let bounds = Aabb::from_min_max(Vec3::new(-1., 0., -1.), Vec3::new(3., 1., 1.));
    let pose = Transform::from_xyz(0., 5., 0.)
        .with_scale(Vec3::new(2., 4., 1.))
        .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
    assert!((mesh_top(&bounds, &GlobalTransform::from(pose)) - 11.).abs() < 1e-5);
}

/// Reconciles the actor-to-bubble map, updates text immediately when another
/// `say` runs, and projects every bubble's actor anchor each frame.
///
/// The camera's own transform is up to date in `Update`; its `GlobalTransform`
/// only re-propagates in `PostUpdate`, so it would be the previous frame's.
/// The world camera is always spawned parentless, so the local transform is
/// the global one and can be read fresh.
pub fn update_speech_bubbles(
    mut commands: Commands,
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    assets: Res<AssetServer>,
    cameras: Query<(&Camera, &Transform), With<WorldCamera>>,
    actors: Query<
        (
            &Transform,
            &Visibility,
            Option<(&ModelChild, &GlobalTransform)>,
        ),
        With<ActorId>,
    >,
    children: Query<&Children>,
    meshes: Query<(&Aabb, &GlobalTransform), With<Mesh3d>>,
    mut bubbles: Query<
        (
            Entity,
            &SpeechBubble,
            &mut Node,
            &ComputedNode,
            &mut Visibility,
        ),
        Without<ActorId>,
    >,
    insets: Option<Res<crate::ui::DeviceInsets>>,
    mut labels: Query<(&SpeechBubbleText, &mut Text)>,
    ui_scale: Res<UiScale>,
) {
    let camera = cameras.iter().next();
    let mut existing = HashSet::new();

    for (entity, bubble, mut node, measured, mut shown) in &mut bubbles {
        let Some(text) = engine.speech.get(&bubble.actor) else {
            commands.entity(entity).despawn();
            continue;
        };
        existing.insert(bubble.actor.clone());

        for (label, mut rendered) in &mut labels {
            if label.actor == bubble.actor && rendered.0 != *text {
                rendered.0.clone_from(text);
            }
        }

        let Some(actor_entity) = engine.entities.get(&bubble.actor) else {
            node.display = Display::None;
            continue;
        };
        let Ok((transform, visibility, model)) = actors.get(*actor_entity) else {
            node.display = Display::None;
            continue;
        };
        let Some(actor) = engine.actor(&bubble.actor) else {
            node.display = Display::None;
            continue;
        };
        let Some((camera, camera_transform)) = camera else {
            node.display = Display::None;
            continue;
        };
        let camera_global = GlobalTransform::from(*camera_transform);
        let mut anchor = world::actor_top(actor, transform, dimension.0);
        if let Some((model, previous)) = model
            && let Some(top) = std::iter::once(model.0)
                .chain(children.iter_descendants(model.0))
                .filter_map(|entity| meshes.get(entity).ok())
                .map(|(bounds, pose)| mesh_top(bounds, pose))
                .filter(|y| y.is_finite())
                .reduce(f32::max)
        {
            // Mesh globals still belong to the previous frame. Follow the actor's current position.
            anchor.y = top - previous.translation().y + transform.translation.y;
        }
        let Ok(viewport) = camera.world_to_viewport(&camera_global, anchor) else {
            node.display = Display::None;
            continue;
        };
        if *visibility == Visibility::Hidden {
            node.display = Display::None;
            continue;
        }

        let offset = engine.project.world.speech_bubble.offset;
        // Whole pixels keep the glyphs put instead of re-blitting them at a
        // new sub-pixel offset every frame while the bubble follows the actor.
        // `world_to_viewport` reads in the camera's logical pixels while a
        // `Val::Px` is in UI logical pixels: the two differ by `UiScale`
        // alone, since the window scale feeds both equally. The offset is UI
        // logical, so it is scaled up into camera pixels before rounding -
        // otherwise a HiDPI bubble sits half as far off as it should.
        let ui = ui_scale.0.max(0.01);
        let mut at = (viewport + Vec2::from_array(offset) * ui).round() / ui;
        node.display = Display::Flex;
        if let Some(size) = camera.logical_viewport_size() {
            let edges = insets
                .as_ref()
                .map_or([0.; 4], |insets| insets.0.map(|v| v / ui));
            let available = size / ui;
            let width = (available.x - edges[0] - edges[2] - 12.).max(1.);
            node.max_width = px(engine
                .project
                .world
                .speech_bubble
                .max_width
                .max(40.)
                .min(width));
            let extent = measured.size() * measured.inverse_scale_factor();
            // Keep measuring while hidden so a returning bubble fits on its first frame.
            let Some(position) = bubble_position(viewport / ui, at, extent, available, edges)
            else {
                shown.set_if_neq(Visibility::Hidden);
                continue;
            };
            at = position;
        }
        shown.set_if_neq(Visibility::Inherited);
        node.left = Val::Px(at.x);
        node.top = Val::Px(at.y);
    }

    for (actor, text) in &engine.speech {
        if !existing.contains(actor) {
            spawn_speech_bubble(
                &mut commands,
                &assets,
                engine.project_dir.as_deref(),
                actor,
                text,
                &engine.project.world.speech_bubble,
            );
        }
    }
}

fn bubble_position(
    speaker: Vec2,
    at: Vec2,
    extent: Vec2,
    size: Vec2,
    [left, top, right, bottom]: [f32; 4],
) -> Option<Vec2> {
    if !Rect::from_corners(Vec2::ZERO, size).contains(speaker) || extent.min_element() <= 0. {
        return None;
    }
    let half = extent.x * 0.5;
    let low = Vec2::new(left + half + 6., top + extent.y + 6.);
    let high = Vec2::new(size.x - right - half - 6., size.y - bottom - 10.);
    Some(at.clamp(low, high.max(low)))
}

#[test]
fn portrait_speech_keeps_the_full_label_inside_cutouts() {
    let room = Vec2::new(360., 740.);
    let extent = Vec2::new(206., 60.);
    let insets = [12., 24., 4., 16.];
    assert_eq!(
        bubble_position(
            Vec2::new(326., 48.),
            Vec2::new(326., 39.),
            extent,
            room,
            insets
        ),
        Some(Vec2::new(247., 90.))
    );
    assert_eq!(
        bubble_position(
            Vec2::new(8., 738.),
            Vec2::new(8., 738.),
            extent,
            room,
            insets
        ),
        Some(Vec2::new(121., 714.))
    );
    for x in [-1., 361.] {
        let offscreen = Vec2::new(x, 200.);
        assert_eq!(
            bubble_position(offscreen, offscreen, extent, room, insets),
            None
        );
    }
    assert_eq!(
        bubble_position(room / 2., room / 2., Vec2::ZERO, room, insets),
        None
    );
}

fn spawn_speech_bubble(
    commands: &mut Commands,
    assets: &AssetServer,
    dir: Option<&std::path::Path>,
    actor: &str,
    text: &str,
    style: &blockloom_core::scene::SpeechBubbleStyle,
) {
    let horizontal = Val::Px(style.padding[0].max(0.0));
    let vertical = Val::Px(style.padding[1].max(0.0));
    let background = world::parse_color(&style.background);
    let border = world::parse_color(&style.border);
    let mut font = TextFont::from_font_size(FontSize::Px(style.font_size.max(1.0)));
    if let Some(path) = style.font_asset.as_ref().filter(|path| !path.is_empty()) {
        font = font.with_font(assets.load(world::asset_path(dir, path)));
    }

    let actor_id = actor.to_string();
    let label_actor = actor_id.clone();
    commands
        .spawn((
            Name::new(format!("speech bubble: {actor}")),
            SpeechBubble { actor: actor_id },
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                max_width: Val::Px(style.max_width.max(40.0)),
                padding: UiRect::new(horizontal, horizontal, vertical, vertical),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            UiTransform::from_translation(Val2::percent(-50.0, -100.0)),
            BackgroundColor(background),
            BorderColor::all(border),
            GlobalZIndex(20),
        ))
        .with_children(|parent| {
            // A rotated square gives the bubble its tail while inheriting the
            // same colors as the body. A future skin asset can replace this
            // presentation without touching actor or VM state.
            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(12.0),
                    height: Val::Px(12.0),
                    left: Val::Percent(50.0),
                    bottom: Val::Px(-7.0),
                    border: UiRect::new(Val::ZERO, Val::Px(2.0), Val::ZERO, Val::Px(2.0)),
                    ..default()
                },
                UiTransform {
                    translation: Val2::percent(-50.0, 0.0),
                    rotation: Rot2::radians(std::f32::consts::FRAC_PI_4),
                    ..default()
                },
                BackgroundColor(background),
                BorderColor::all(border),
            ));
            parent.spawn((
                SpeechBubbleText { actor: label_actor },
                Text::new(text),
                font,
                TextColor(world::parse_color(&style.text)),
                TextLayout {
                    justify: Justify::Center,
                    ..default()
                },
            ));
        });
}

// ─── The interface the blocks build ────────────────────────────────────────

/// Applies this step's interface effects to the id map, and the pause ones
/// to the engine and its scheduler. Runs inside the fixed step, before the
/// effect list is cleared; the drawing half happens per frame below.
pub fn apply_ui_effects(
    effects: Res<PendingEffects>,
    mut manager: ResMut<UiManager>,
    mut engine: NonSendMut<Engine>,
    time: Res<Time>,
) {
    if !engine.running {
        return;
    }
    if engine.interface_stale {
        crate::world::load_interface(&mut engine, &mut manager);
    }
    for effect in &effects.0 {
        match effect {
            Effect::ShowElement { element } => {
                if element.id.is_empty() {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: "a show block needs an id to name its element by".to_string(),
                    });
                    continue;
                }
                // A menu behind a locked pointer is a dead menu: the clicks
                // would land at the centre of the screen. Say so rather than
                // letting it fail silently - the game unlocks, not us.
                if element.modal && engine.wants_cursor_locked {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: "modal shown while pointer locked - unlock mouse to click it"
                            .to_string(),
                    });
                }
                manager.show(element.clone());
            }
            Effect::HideElement { id, all } => manager.hide(id, *all),
            Effect::DeleteElement { id } => manager.delete(id),
            Effect::SetScreenOpen { screen, open } => {
                if !manager.open_screen(screen, *open) {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: format!("this scene draws no screen called \"{screen}\""),
                    });
                }
            }
            Effect::SetUiProp { id, prop, value } => {
                if !manager.set(id, *prop, value) {
                    // A script may style an element before showing it (the HUD
                    // stylesheet does); keep the write for the node's creation.
                    if *prop == blockloom_core::ui::UiProp::Style
                        && matches!(value, blockloom_core::value::Evaluated::Text(_))
                    {
                        manager.defer_style(id, &value.as_text());
                    } else {
                        bridge::send(&RuntimeMessage::Error {
                            actor: String::new(),
                            message: format!("there's no interface element called \"{id}\""),
                        });
                    }
                }
            }
            // An id nothing answers to takes the keyboard back rather than
            // reporting: `clear focus` is the same act with an empty id, and
            // clicking away has always released it silently.
            Effect::SetFocus { id } => {
                manager.focus_on(if id.is_empty() { None } else { Some(id) })
            }
            Effect::SetUiTheme { theme } => manager.set_theme(*theme),
            Effect::SetPaused { paused } => {
                let now = time.elapsed_secs_f64();
                world::set_paused(&mut engine, *paused, now);
            }
            _ => {}
        }
    }
}

/// An element's own box, and what a `set` can do to it.
type Styled<'a> = (&'a mut Node, &'a mut BackgroundColor);
/// Which entities that means: the element itself, not the two pieces inside
/// one that follow its value rather than its style.
type OwnNode = (
    Without<UiSliderFill>,
    Without<UiToggleLamp>,
    Without<UiRadialSegment>,
);

/// The text inside an element, and everything a `set` can do to it. Named
/// because a Bevy query of four components is a mouthful in a signature.
type Words<'a> = (
    Entity,
    &'a UiElementText,
    &'a mut Text,
    &'a mut TextFont,
    &'a mut TextColor,
);

/// Despawns the entities the manager has finished with. A panel's despawn
/// takes its children with it, so one of those may already be gone by the
/// time its own turn comes - hence the tolerant despawn.
pub fn despawn_dropped(commands: &mut Commands, manager: &mut UiManager) {
    for entity in manager.take_dropped() {
        if entity != Entity::PLACEHOLDER {
            commands.entity(entity).try_despawn();
        }
    }
}

/// The node the flat interface hangs off.
pub(crate) fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            Name::new("interface"),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            // Over the world and the speech bubbles both.
            GlobalZIndex(40),
            UiRoot,
            UiTransform::default(),
        ))
        .id()
}

/// Builds the entity for every element that has just been made, drops the
/// ones that have gone, and writes each changed element's own properties.
pub fn draw_ui(
    mut commands: Commands,
    mut manager: ResMut<UiManager>,
    document: Res<crate::engine::SceneDocument>,
    assets: Res<AssetServer>,
    roots: Query<Entity, With<UiRoot>>,
    // An element's own node, told apart from the two pieces inside one that
    // follow its value rather than its style - otherwise the three would be
    // asking for the same `Node` and `BackgroundColor` at once.
    mut nodes: Query<Styled, OwnNode>,
    mut labels: Query<Words>,
    mut fills: Query<(&UiSliderFill, &mut Node), Without<UiRadialSegment>>,
    mut radials: Query<(&UiRadialSegment, &mut Node), Without<UiSliderFill>>,
    mut lamps: Query<(&UiToggleLamp, &mut BackgroundColor)>,
) {
    despawn_dropped(&mut commands, &mut manager);

    let dir = document.dir.clone();
    let focused = manager.focus().unwrap_or_default().to_string();
    let theme = manager.theme();
    let palette = manager.palette().clone();
    let mut screen = roots.iter().next();
    let mut pending = manager.take_pending();
    // Draw parents first so deferred children keep their authored sibling order.
    pending.sort_by_cached_key(|id| {
        let mut depth = 0;
        let mut current = manager.get(id);
        while let Some(node) = current {
            if node.parent.is_empty() || depth >= manager.ids().len() {
                break;
            }
            depth += 1;
            current = manager.get(&node.parent);
        }
        depth
    });
    for id in pending {
        let Some(node) = manager.get(&id) else {
            continue;
        };
        let parent = node.parent.clone();
        // A parented element hangs off its parent's node; a top-level one
        // hangs off the screen root, which is made once and remembered -
        // a command is deferred, so the query can't see it this frame.
        let under = if parent.is_empty() {
            match manager.home(&id) {
                Some((_, panel)) => panel,
                None => *screen.get_or_insert_with(|| spawn_root(&mut commands)),
            }
        } else {
            match manager.get(&parent).map(|above| above.entity) {
                Some(entity) if entity != Entity::PLACEHOLDER => entity,
                // Its parent hasn't been drawn yet, so there is nothing to
                // hang it off. Back in the queue for the next frame rather
                // than dropped on the floor.
                _ => {
                    manager.defer(&id);
                    continue;
                }
            }
        };
        let entity = spawn_element(
            &mut commands,
            &assets,
            dir.as_deref(),
            node,
            id == focused,
            theme,
            &palette,
        );
        commands.entity(under).add_child(entity);
        manager.attach(&id, entity);
    }

    // An element spawned a moment ago isn't in the world yet - a command is
    // deferred - so its first pass here finds nothing and is kept for the
    // next frame rather than lost.
    let mut unseen = Vec::new();
    for id in manager.take_dirty() {
        let Some(element) = manager.get(&id) else {
            continue;
        };
        if element.entity == Entity::PLACEHOLDER {
            unseen.push(id);
            continue;
        }
        let Ok((mut node, mut background)) = nodes.get_mut(element.entity) else {
            unseen.push(id);
            continue;
        };
        let canvas = manager
            .get(&element.parent)
            .is_some_and(|n| n.kind == UiKind::Canvas);
        let old_size = (node.width, node.height);
        let was_hidden = node.display == Display::None;
        *node = crate::ui::layout_node(element, canvas);
        // The open list extends over later siblings, including wrist controls.
        if element.kind == UiKind::Select {
            commands
                .entity(element.entity)
                .insert(ZIndex(i32::from(element.expanded)));
        }
        if element.transition > 0. {
            node.display = if element.kind == UiKind::Grid {
                Display::Grid
            } else {
                Display::Flex
            };
        }
        if manager.get(&element.parent).is_some_and(|n| {
            matches!(
                n.kind,
                UiKind::HorizontalBox | UiKind::WrapBox | UiKind::Grid | UiKind::Tabs
            )
        }) && element.spec.size[0] <= 0.
            && element.style.width.is_none()
            && element
                .layout
                .as_ref()
                .is_none_or(|l| l.width == blockloom_core::ui::UiLength::Auto)
        {
            node.width = Val::Auto;
        }
        let paint = manager.paint(element);
        let local_theme = element.theme.unwrap_or(theme);
        let fade = manager.opacity_of(&id);
        let target = faded(
            paint
                .background
                .as_ref()
                .map(|hex| world::parse_color(hex))
                .unwrap_or_else(|| {
                    let fill = palette.background(local_theme, element.kind, id == focused);
                    // Keep the next control's text from showing through an open list.
                    if manager
                        .get(&element.parent)
                        .is_some_and(|n| n.kind == UiKind::Select)
                    {
                        fill.with_alpha(1.0)
                    } else {
                        fill
                    }
                }),
            fade,
        );
        if element.transition > 0. {
            commands
                .entity(element.entity)
                .insert(crate::ui_systems::UiTween {
                    start: background.0,
                    end: target,
                    elapsed: 0.,
                    duration: element.transition,
                    width: (old_size.0, node.width),
                    height: (old_size.1, node.height),
                    hide: !element.on(),
                    show: was_hidden && element.on(),
                });
        } else {
            *background = BackgroundColor(target);
        }
        node.border_radius = BorderRadius::all(Val::Px(
            paint.radius.unwrap_or_else(crate::ui::corner_radius),
        ));
        node.border = UiRect::all(Val::Px(paint.border_width.unwrap_or(0.).max(0.)));
        commands
            .entity(element.entity)
            .insert(BorderColor::all(faded(
                paint
                    .border_color
                    .as_ref()
                    .map(|hex| world::parse_color(hex))
                    .unwrap_or(Color::NONE),
                fade,
            )));
        commands.entity(element.entity).insert(BoxShadow(
            paint
                .shadow
                .as_ref()
                .map(|hex| {
                    vec![ShadowStyle {
                        color: faded(world::parse_color(hex), fade),
                        x_offset: Val::Px(2.),
                        y_offset: Val::Px(3.),
                        blur_radius: Val::Px(8.),
                        ..default()
                    }]
                })
                .unwrap_or_default(),
        ));
        if element.parent.is_empty() || canvas {
            let mut transform = if element.layout.as_ref().is_some_and(|l| l.absolute) {
                UiTransform::default()
            } else {
                let at = crate::ui::anchoring(element.spec.anchor, element.spec.offset);
                UiTransform::from_translation(at.self_shift)
            };
            transform.rotation = Rot2::degrees(element.fx.rotation);
            commands.entity(element.entity).insert(transform);
        }
        let picture = element.picture(&paint);
        if element.kind == UiKind::Image && !picture.is_empty() {
            let mut image = image_node(
                assets.load(world::asset_path(dir.as_deref(), picture)),
                &paint,
            );
            image.color = faded(image.color, fade);
            commands.entity(element.entity).insert(image);
        }
        let wanted = crate::ui::display_text(element, id == focused);
        for (text_entity, owner, mut text, mut font, mut color) in &mut labels {
            if owner.0 != id {
                continue;
            }
            font.font_size = FontSize::Px(paint.text_size.unwrap_or_else(crate::ui::text_size));
            if !paint.fonts.is_empty() {
                font.font = bevy::text::FontSource::List(
                    paint
                        .fonts
                        .iter()
                        .map(|f| {
                            if f.starts_with("assets/") {
                                bevy::text::FontSource::Handle(
                                    assets.load(world::asset_path(dir.as_deref(), f)),
                                )
                            } else {
                                bevy::text::FontSource::Family(f.clone().into())
                            }
                        })
                        .collect(),
                );
            } else {
                font.font = default();
            }
            if element.kind == UiKind::RichText {
                text.0.clear();
                commands.entity(text_entity).despawn_children();
                commands.entity(text_entity).with_children(|root| {
                    for run in blockloom_core::ui::rich_text(&wanted) {
                        root.spawn((
                            TextSpan::new(run.text),
                            TextFont {
                                font_size: FontSize::Px(paint.text_size.unwrap_or(16.)),
                                weight: if run.bold {
                                    bevy::text::FontWeight::BOLD
                                } else {
                                    bevy::text::FontWeight::NORMAL
                                },
                                style: if run.italic {
                                    bevy::text::FontStyle::Italic
                                } else {
                                    bevy::text::FontStyle::Normal
                                },
                                ..font.clone()
                            },
                            TextColor(faded(
                                run.color
                                    .as_ref()
                                    .map(|c| world::parse_color(c))
                                    .unwrap_or_else(|| {
                                        paint
                                            .text_color
                                            .as_ref()
                                            .map(|c| world::parse_color(c))
                                            .unwrap_or_else(|| palette.text(local_theme))
                                    }),
                                fade,
                            )),
                        ));
                    }
                });
            } else if text.0 != wanted {
                text.0.clone_from(&wanted);
            }
            *color = TextColor(faded(
                match &paint.text_color {
                    Some(hex) => world::parse_color(hex),
                    None => palette.text(local_theme),
                },
                fade,
            ));
        }
        // A slider's fill and a toggle's lamp are the only two whose look is
        // their value rather than their style.
        let fraction = slider_fraction(element);
        for (owner, mut bar) in &mut fills {
            if owner.0 == id {
                bar.width = Val::Percent(fraction * 100.0);
            }
        }
        for (segment, mut part) in &mut radials {
            if segment.0 == id {
                part.display = if segment.1 <= fraction {
                    Display::Flex
                } else {
                    Display::None
                };
            }
        }
        let on = element.value.as_bool();
        for (owner, mut lamp) in &mut lamps {
            if owner.0 == id {
                *lamp = BackgroundColor(faded(
                    toggle_lamp_color(&palette, local_theme, &paint, on),
                    fade,
                ));
            }
        }
    }
    for id in unseen {
        manager.mark_dirty(&id);
    }
}

/// `color` with its alpha scaled by an element's effective opacity.
fn faded(color: Color, opacity: f32) -> Color {
    if opacity >= 1.0 {
        return color;
    }
    color.with_alpha(color.alpha() * opacity)
}

/// Turns elements whose rotation was written, about their centres. The
/// anchor's shift lives in the same transform's translation and stays.
pub fn apply_fx_rotation(mut manager: ResMut<UiManager>, mut transforms: Query<&mut UiTransform>) {
    for (id, entity, degrees) in manager.fx_pending() {
        // A spawn is deferred, so the transform may not exist for a frame.
        if let Ok(mut transform) = transforms.get_mut(entity) {
            let rotation = Rot2::degrees(degrees);
            if transform.rotation != rotation {
                transform.rotation = rotation;
            }
            manager.fx_done(&id);
        }
    }
}

/// Where along its own ends a slider currently stands, as a fraction.
fn slider_fraction(node: &crate::ui::UiNode) -> f32 {
    let [low, high] = node.range;
    let span = high - low;
    if span.abs() < f32::EPSILON {
        return 0.0;
    }
    ((node.value.as_number().unwrap_or(0.0) as f32 - low) / span).clamp(0.0, 1.0)
}

/// A bar's track follows its `background` style, defaulting to the theme's
/// track. A bar's fill follows its `text_color` style, defaulting to the
/// theme's accent - so a project can paint health, stamina and boss bars
/// without new properties. A style set after spawn only takes on a rebuild.
fn bar_track_color(palette: &crate::ui::Palette, theme: UiTheme, paint: &UiPaint) -> Color {
    paint
        .background
        .as_ref()
        .map(|hex| world::parse_color(hex))
        .unwrap_or_else(|| palette.track(theme))
}

/// A bar's fill. See [`bar_track_color`].
fn bar_fill_color(palette: &crate::ui::Palette, theme: UiTheme, paint: &UiPaint) -> Color {
    paint
        .text_color
        .as_ref()
        .map(|hex| world::parse_color(hex))
        .unwrap_or_else(|| palette.accent(theme))
}

/// A toggle's lamp when on follows its `border_color` style, so the lamp can
/// be tinted while the caption keeps its own text color. Falls back to the
/// theme's toggle color.
fn toggle_lamp_color(
    palette: &crate::ui::Palette,
    theme: UiTheme,
    paint: &UiPaint,
    on: bool,
) -> Color {
    if !on {
        return palette.toggle(theme, false);
    }
    paint
        .border_color
        .as_ref()
        .map(|hex| world::parse_color(hex))
        .unwrap_or_else(|| palette.toggle(theme, true))
}

fn spawn_element(
    commands: &mut Commands,
    assets: &AssetServer,
    dir: Option<&std::path::Path>,
    node: &crate::ui::UiNode,
    focused: bool,
    theme: blockloom_core::ui::UiTheme,
    palette: &crate::ui::Palette,
) -> Entity {
    let id = node.spec.id.clone();
    let parented = !node.parent.is_empty();
    let base = crate::ui::layout_node(node, false);
    let mut entity = commands.spawn((
        Name::new(format!("ui: {id}")),
        base,
        BackgroundColor(palette.background(theme, node.kind, focused)),
        UiTransform::default(),
    ));
    if node.kind.scrollable() {
        entity.insert(ScrollPosition::default());
    }
    // A top-level element takes its anchor's share of its own size back off,
    // so a right-anchored one ends up inside the window rather than past it.
    if !parented && node.layout.as_ref().is_none_or(|l| !l.absolute) {
        let at = crate::ui::anchoring(node.spec.anchor, node.spec.offset);
        entity.insert(UiTransform::from_translation(at.self_shift));
    }

    match node.kind {
        // An image is the one element whose content is a file rather than
        // words, so it carries the texture itself and no text node.
        UiKind::Image => {
            let path = node.picture(&node.styles.normal);
            if !path.is_empty() {
                entity.insert(image_node(
                    assets.load(world::asset_path(dir, path)),
                    &node.styles.normal,
                ));
            }
        }
        UiKind::Slider | UiKind::Progress | UiKind::Scrollbar => {
            let value = id.clone();
            let local = node.theme.unwrap_or(theme);
            let track = bar_track_color(palette, local, &node.styles.normal);
            let fill = bar_fill_color(palette, local, &node.styles.normal);
            entity.with_children(|parent| {
                parent
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(crate::ui::track_height()),
                            border_radius: BorderRadius::all(Val::Px(
                                crate::ui::track_height() / 2.0,
                            )),
                            ..default()
                        },
                        BackgroundColor(track),
                    ))
                    .with_children(|track| {
                        track.spawn((
                            UiSliderFill(value),
                            Node {
                                width: Val::Percent(0.0),
                                height: Val::Percent(100.0),
                                border_radius: BorderRadius::all(Val::Px(
                                    crate::ui::track_height() / 2.0,
                                )),
                                ..default()
                            },
                            BackgroundColor(fill),
                        ));
                    });
            });
        }
        UiKind::RadialProgress => {
            let local = node.theme.unwrap_or(theme);
            let fill = bar_fill_color(palette, local, &node.styles.normal);
            entity.with_children(|parent| {
                for i in 0..64 {
                    let angle = i as f32 * std::f32::consts::TAU / 64.;
                    parent.spawn((
                        UiRadialSegment(id.clone(), (i + 1) as f32 / 64.),
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(48. + angle.sin() * 40.),
                            top: Val::Percent(48. - angle.cos() * 40.),
                            width: Val::Percent(4.),
                            height: Val::Percent(12.),
                            ..default()
                        },
                        UiTransform::from_rotation(Rot2::radians(angle)),
                        BackgroundColor(fill),
                    ));
                }
            });
        }
        UiKind::Spacer
        | UiKind::Canvas
        | UiKind::VerticalBox
        | UiKind::HorizontalBox
        | UiKind::Grid
        | UiKind::WrapBox
        | UiKind::SizeBox
        | UiKind::ListView
        | UiKind::Tabs => {}
        UiKind::Toggle => {
            let lamp = id.clone();
            let caption = id.clone();
            let local = node.theme.unwrap_or(theme);
            let lit = toggle_lamp_color(palette, local, &node.styles.normal, node.value.as_bool());
            entity.with_children(|parent| {
                parent.spawn((
                    UiToggleLamp(lamp),
                    Node {
                        width: Val::Px(crate::ui::knob_size()),
                        height: Val::Px(crate::ui::knob_size()),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(lit),
                ));
                parent.spawn((
                    UiElementText(caption),
                    Text::new(crate::ui::text_of(node)),
                    TextFont::from_font_size(FontSize::Px(crate::ui::text_size())),
                    TextColor(palette.text(theme)),
                ));
            });
        }
        // Everything else says its piece in words. A panel's is its title
        // row, which an empty title leaves off entirely.
        UiKind::Panel | UiKind::List if node.spec.content.trim().is_empty() => {}
        _ => {
            let caption = id.clone();
            let words = crate::ui::text_of(node);
            entity.with_children(|parent| {
                parent.spawn((
                    UiElementText(caption),
                    Text::new(words),
                    TextFont::from_font_size(FontSize::Px(crate::ui::text_size())),
                    TextColor(palette.text(theme)),
                ));
            });
        }
    }
    entity.id()
}

/// An image widget's node with the fit its style asks for.
fn image_node(image: Handle<Image>, paint: &UiPaint) -> ImageNode {
    use blockloom_core::ui::UiImageFit;
    let mut node = ImageNode::new(image);
    node.image_mode = match paint.image_fit {
        None => NodeImageMode::Auto,
        Some(UiImageFit::Stretch) => NodeImageMode::Stretch,
        Some(UiImageFit::Tiled) => NodeImageMode::Tiled {
            tile_x: true,
            tile_y: true,
            stretch_value: 1.0,
        },
        Some(UiImageFit::Sliced {
            border: [l, r, t, b],
        }) => NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect {
                min_inset: Vec2::new(l, t),
                max_inset: Vec2::new(r, b),
            },
            ..default()
        }),
    };
    node
}

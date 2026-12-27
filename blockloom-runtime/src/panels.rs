//! Screens on panels in a 3D world: standing somewhere, riding an actor, or
//! on a headset player's head or hand. Each panel's widgets are laid out and
//! drawn by the same systems as the flat interface, onto a texture the panel
//! shows. With a headset, what is flat goes on a panel too.

use crate::edit::{self, SceneEditor, ScreenAt};
use crate::engine::{ActorId, Dimension, Engine, PendingEffects, PhysicsPose, PrevPose};
use crate::grab::HeldNow;
use crate::queries::QueryAccess;
use crate::ui::{UiManager, UiRoot};
use crate::world::WorldCamera;
use crate::xr::{Hand, Headset, PlayerSpace};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::ecs::system::SystemParam;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::transform::TransformSystems;
use bevy::ui::{ComputedNode, IsDefaultUiCamera, UiGlobalTransform, UiTargetCamera};
use bevy::window::PrimaryWindow;
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use blockloom_core::ui_space::{UiPlace, UiSpace};
use blockloom_protocol::RuntimeMessage;
use std::collections::HashMap;

/// The panel everything flat is on under a headset. Screens' own panels are
/// named by their file, which is never empty.
pub const FLAT: &str = "";

/// The keyboard a headset player types on (`xr/keyboard.rs`).
pub const KEYBOARD: &str = "/keyboard";

/// Pixels per interface pixel on the flat panel, which fills more of a
/// headset's view than a window fills of a desk.
const FLAT_SHARPNESS: f32 = 2.0;

/// How far the head turns or moves from a following panel before it comes
/// along, and how close counts as caught up.
const SLACK_TURN: f32 = 0.6;
const SLACK_MOVE: f32 = 0.35;
const CAUGHT_UP: f32 = 0.03;

/// Drawn over the world, as a depth bias: nothing in front of the camera is
/// nearer. The pointer is drawn over that.
pub const ON_TOP: f32 = 1.0e8;

/// What makes a panel's texture and camera, so a change remakes them.
#[derive(Clone, PartialEq, Debug)]
struct Make {
    pixels: UVec2,
    scale: f32,
    on_top: bool,
    bend: Option<f32>,
}

#[derive(Component)]
pub struct Panel {
    /// The screen file it shows, or [`FLAT`].
    pub key: String,
    space: UiSpace,
    make: Make,
    camera: Entity,
    /// The node its screen's widgets hang off. The flat panel shows the
    /// interface's own.
    root: Option<Entity>,
    rest: Option<Rest>,
    /// What it stood on when last placed.
    base: Transform,
}

#[cfg_attr(not(headset), allow(dead_code))]
impl Panel {
    pub fn root(&self) -> Option<Entity> {
        self.root
    }

    pub fn pixels(&self) -> Vec2 {
        self.make.pixels.as_vec2()
    }
}

/// A panel's interface root, sized by its own texture.
#[derive(Component)]
pub struct PanelRoot(pub UVec2);

/// The panel something flat is on: straight ahead, following the head.
fn flat_space(window: Vec2) -> UiSpace {
    let pixels = (window * FLAT_SHARPNESS).as_uvec2();
    UiSpace {
        on: UiPlace::Head,
        position: [0.0, -0.05, -1.6],
        width: 1.7,
        resolution: pixels.to_array(),
        on_top: true,
        ..UiSpace::default()
    }
}

/// Lies below the eyes like a tray, in reach of both hands' pointers.
fn keyboard_space() -> UiSpace {
    UiSpace {
        on: UiPlace::Head,
        position: [0.0, -0.42, -0.7],
        rotation: [-38.0, 0.0, 0.0],
        width: 0.66,
        resolution: [1100, 500],
        on_top: true,
        ..UiSpace::default()
    }
}

/// Whether a screen gets a panel. One that doesn't draws flat. `worn` says
/// there is a head and hands: a headset's, or the scene view's stand-in.
fn on_panel(space: &UiSpace, worn: bool) -> bool {
    match space.on {
        UiPlace::Window => false,
        UiPlace::World | UiPlace::Actor => true,
        UiPlace::Head | UiPlace::LeftHand | UiPlace::RightHand => worn,
    }
}

pub fn register(app: &mut App) {
    #[cfg(all(headset, target_os = "android"))]
    app.add_systems(Last, skip_unseen_panels.run_if(resource_exists::<Headset>));
    app.init_resource::<Aimed>()
        .add_systems(
            FixedUpdate,
            apply_verbs
                .after(crate::world::apply_common)
                .before(crate::world::clear_effects)
                .in_set(crate::world::SimulationSet),
        )
        .add_systems(
            PostUpdate,
            (stand_in, place, hold_for_editing)
                .chain()
                .after(TransformSystems::Propagate)
                .before(VisibilitySystems::CheckVisibility),
        );
}

// The panel stays interactive. Sync reactivates its texture camera before visibility each frame.
#[cfg(any(all(headset, target_os = "android"), test))]
fn skip_unseen_panels(panels: Query<(&Panel, &ViewVisibility)>, mut cameras: Query<&mut Camera>) {
    for (panel, seen) in &panels {
        if !seen.get()
            && ![FLAT, KEYBOARD].contains(&panel.key.as_str())
            && let Ok(mut camera) = cameras.get_mut(panel.camera)
            && camera.is_active
        {
            camera.is_active = false;
        }
    }
}

/// Makes a panel for every screen that is on something, moves screens'
/// widgets between them and the window, and drops panels nothing is on.
#[allow(clippy::too_many_arguments)]
pub fn sync(
    mut commands: Commands,
    mut manager: ResMut<UiManager>,
    dimension: Res<Dimension>,
    (headset, editor): (Option<Res<Headset>>, Res<SceneEditor>),
    cameras: Query<&Camera, With<WorldCamera>>,
    actors: Query<&ActorId>,
    mut panels: Query<(Entity, &mut Panel, &mut Visibility)>,
    mut lenses: Query<&mut Camera, Without<WorldCamera>>,
    parents: Query<&ChildOf>,
    flat: Query<Entity, (With<UiRoot>, Without<PanelRoot>)>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let headset = headset.is_some();
    let mut wanted: Vec<(String, UiSpace, f32)> = Vec::new();
    if dimension.0.is_3d() {
        wanted.extend(
            manager
                .spaces()
                .filter(|(_, space)| on_panel(space, headset || editor.mannequin.is_some()))
                .map(|(path, space)| (path.to_string(), space.clone(), 1.0)),
        );
        if headset
            && let Some(window) = cameras
                .iter()
                .next()
                .and_then(Camera::logical_viewport_size)
        {
            wanted.push((FLAT.into(), flat_space(window), FLAT_SHARPNESS));
        }
        if headset && manager.focus().is_some() {
            wanted.push((KEYBOARD.into(), keyboard_space(), 1.0));
        }
    }

    let mut roots: HashMap<String, Entity> = HashMap::new();
    let mut stale: Vec<(Entity, Entity, Option<Entity>)> = Vec::new();
    for (entity, mut panel, mut visibility) in &mut panels {
        let make = |space: &UiSpace, scale| Make {
            pixels: UVec2::from_array(space.pixels()),
            scale,
            on_top: space.on_top,
            bend: space.bend(),
        };
        let found = wanted
            .iter()
            .position(|(key, space, scale)| *key == panel.key && make(space, *scale) == panel.make);
        let Some(found) = found else {
            stale.push((entity, panel.camera, panel.root));
            continue;
        };
        let (key, space, _) = wanted.swap_remove(found);
        // Moved to something else, it settles there afresh.
        if panel.space.on != space.on {
            panel.rest = None;
        }
        if panel.space != space {
            panel.space = space;
        }
        // A health bar goes with its enemy.
        let there = panel.space.on != UiPlace::Actor
            || actors.iter().any(|actor| actor.0 == panel.space.actor);
        let shown = [FLAT, KEYBOARD].contains(&key.as_str()) || there && manager.screen_shown(&key);
        visibility.set_if_neq(if shown {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
        if let Ok(mut lens) = lenses.get_mut(panel.camera)
            && lens.is_active != shown
        {
            lens.is_active = shown;
        }
        if let Some(root) = panel.root {
            roots.insert(key, root);
        }
    }
    for (key, space, scale) in wanted {
        let root = spawn(
            &mut commands,
            &mut images,
            &mut meshes,
            &mut materials,
            &key,
            space,
            scale,
        );
        if let Some(root) = root {
            roots.insert(key, root);
        }
    }

    // Widgets move before the panel they were on goes.
    let mut flat = flat.iter().next();
    for (path, widget) in manager.screen_widgets() {
        let Ok(parent) = parents.get(widget) else {
            continue;
        };
        let home = match roots.get(&path) {
            Some(root) => *root,
            None => *flat.get_or_insert_with(|| crate::overlay::spawn_root(&mut commands)),
        };
        if parent.parent() != home {
            commands.entity(home).add_child(widget);
        }
    }
    roots.remove(KEYBOARD);
    manager.set_homes(roots);
    for (panel, camera, root) in stale {
        for entity in [Some(panel), Some(camera), root].into_iter().flatten() {
            commands.entity(entity).despawn();
        }
    }
}

fn spawn(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    key: &str,
    space: UiSpace,
    scale: f32,
) -> Option<Entity> {
    let pixels = UVec2::from_array(space.pixels());
    let mut image =
        Image::new_target_texture(pixels.x, pixels.y, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let image = images.add(image);
    let mut camera = commands.spawn((
        Name::new("interface panel camera"),
        Camera2d,
        Camera {
            // Before the world's, which shows the texture.
            order: -10,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(ImageRenderTarget {
            handle: image.clone(),
            scale_factor: scale,
        }),
        RenderLayers::none(),
        Msaa::Off,
        Tonemapping::None,
    ));
    if key == FLAT {
        // Whatever names no camera is flat: the interface, washes, bubbles.
        camera.insert(IsDefaultUiCamera);
    }
    let camera = camera.id();
    let root = (key != FLAT).then(|| {
        commands
            .spawn((
                Name::new("interface panel"),
                Node {
                    position_type: PositionType::Absolute,
                    ..default()
                },
                UiTargetCamera(camera),
                UiTransform::default(),
                PanelRoot(pixels),
            ))
            .id()
    });
    let make = Make {
        pixels,
        scale,
        on_top: space.on_top,
        bend: space.bend(),
    };
    commands.spawn((
        Name::new("interface panel"),
        Mesh3d(
            meshes.add(
                make.bend
                    .map_or_else(|| Rectangle::new(1.0, 1.0).into(), bent),
            ),
        ),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(image),
            unlit: true,
            fog_enabled: false,
            // The interface is drawn over nothing, which leaves it this way.
            alpha_mode: AlphaMode::Premultiplied,
            depth_bias: if make.on_top { ON_TOP } else { 0.0 },
            ..default()
        })),
        // Nowhere to be until `place` says.
        Visibility::Hidden,
        NotShadowCaster,
        NotShadowReceiver,
        Panel {
            key: key.to_string(),
            space,
            make,
            camera,
            root,
            rest: None,
            base: Transform::IDENTITY,
        },
    ));
    root
}

/// A panel a metre along its curve and a metre high, its sides brought
/// towards whoever is in front of it.
fn bent(bend: f32) -> Mesh {
    // Fine enough that its edges read as a curve.
    let columns = (bend.to_degrees() / 4.0).ceil().max(2.0) as u32;
    let (mut positions, mut normals, mut uvs) = (vec![], vec![], vec![]);
    for column in 0..=columns {
        let along = column as f32 / columns as f32;
        let (sin, cos) = ((along - 0.5) * bend).sin_cos();
        for (y, v) in [(0.5, 0.0), (-0.5, 1.0)] {
            positions.push([sin / bend, y, (1.0 - cos) / bend]);
            normals.push([-sin, 0.0, cos]);
            uvs.push([along, v]);
        }
    }
    let faces = (0..columns).flat_map(|column| {
        let i = column * 2;
        [i, i + 1, i + 2, i + 2, i + 1, i + 3]
    });
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(faces.collect()))
}

/// Where a panel that follows the head has settled, in the player's space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rest {
    at: Vec3,
    yaw: f32,
    moving: bool,
}

/// Follows the head loosely: still while it looks around, then along once it
/// has gone too far. A panel stuck to the head is hard to read and to wear.
fn follow(rest: Option<Rest>, head: &Transform, dt: f32) -> Rest {
    let level = crate::xr::level(head);
    let yaw = level.rotation.to_euler(EulerRot::YXZ).0;
    let Some(mut rest) = rest else {
        return Rest {
            at: head.translation,
            yaw,
            moving: false,
        };
    };
    let turn = |from: f32| {
        (yaw - from + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
    };
    let gone = turn(rest.yaw).abs() / SLACK_TURN;
    let gone = gone.max(rest.at.distance(head.translation) / SLACK_MOVE);
    rest.moving = gone > if rest.moving { CAUGHT_UP } else { 1.0 };
    if rest.moving {
        let step = 1.0 - (-6.0 * dt.max(0.0)).exp();
        rest.yaw += turn(rest.yaw) * step;
        rest.at = rest.at.lerp(head.translation, step);
    }
    rest
}

/// Somebody to wear what is on a head or a hand while the scene is edited:
/// the game's player as a headset would play them, or whoever looks through
/// its camera.
fn stand_in(
    engine: NonSend<Engine>,
    mut editor: ResMut<SceneEditor>,
    dimension: Res<Dimension>,
    headset: Option<Res<Headset>>,
    poses: Query<&PhysicsPose>,
) {
    let wearer = (dimension.0.is_3d() && headset.is_none() && edit::editing(&engine, &editor))
        .then(|| {
            let world = &engine.project.world;
            let worn = |space: &UiSpace| space.on.worn();
            if !world.screens.iter().any(|layer| worn(&layer.space)) {
                return None;
            }
            let player = engine.project.actors.iter().find_map(|actor| {
                let spec = actor.components.vr_player().filter(|spec| spec.enabled)?;
                let body = actor.components.character_controller();
                let pose = poses.get(*engine.entities.get(&actor.id)?).ok()?.0;
                let down = body.map_or(0.0, |b| b.height * 0.5 - b.center[1] + b.skin_width);
                let eyes = if spec.seated {
                    spec.eye_height
                } else {
                    body.map_or(spec.eye_height, |b| b.height * 0.93)
                };
                let feet = pose.translation - Vec3::Y * down;
                let mut root = crate::xr::level(&pose);
                root.translation = feet;
                Some((root, eyes))
            });
            Some(match player {
                Some((root, eyes)) => mannequin(root, eyes),
                None => {
                    let looks = Transform::from_translation(world.camera.position.into())
                        .looking_at(world.camera.look_at.into(), Vec3::Y);
                    mannequin(crate::xr::level(&looks), 0.0)
                }
            })
        })
        .flatten();
    if editor.mannequin != wearer {
        editor.mannequin = wearer;
    }
}

/// A player at rest: hands in front of the waist, thumbs up.
fn mannequin(root: Transform, eyes: f32) -> PlayerSpace {
    let hand = |side: f32| crate::xr::HandPose {
        tracked: true,
        // A grip's -Z leaves the top of the fist, and its +Y is the wrist's.
        grip: Transform::from_xyz(side * 0.2, eyes - 0.45, -0.35)
            .with_rotation(Quat::from_rotation_x(70f32.to_radians())),
        ..default()
    };
    PlayerSpace {
        root,
        head: Transform::from_xyz(0.0, eyes, 0.0),
        left: hand(-1.0),
        right: hand(1.0),
        ..default()
    }
}

/// Gives every screen's panel the pose the scene view drags things by, and
/// tells it what each stands on.
fn hold_for_editing(
    mut commands: Commands,
    engine: NonSend<Engine>,
    mut editor: ResMut<SceneEditor>,
    mut panels: Query<(
        Entity,
        &Panel,
        &Transform,
        Option<(&mut PhysicsPose, &mut PrevPose)>,
    )>,
) {
    let editing = edit::editing(&engine, &editor);
    let mut screens = HashMap::new();
    for (entity, panel, at, pose) in &mut panels {
        match pose {
            Some((mut pose, mut last)) if editing => {
                pose.0 = *at;
                last.0 = *at;
            }
            Some(_) => {
                commands.entity(entity).remove::<(PhysicsPose, PrevPose)>();
            }
            None if editing => {
                commands
                    .entity(entity)
                    .insert((PhysicsPose(*at), PrevPose(*at)));
            }
            None => {}
        }
        if editing && panel.key != FLAT {
            editor.settle_screen(&panel.key, &panel.space);
            let screen = ScreenAt {
                entity,
                base: panel.base,
                space: panel.space.clone(),
            };
            screens.insert(edit::screen_id(&panel.key), screen);
        }
    }
    if !(screens.is_empty() && editor.screens.is_empty()) {
        editor.screens = screens;
    }
}

/// Puts every panel where what it is on has got to.
fn place(
    time: Res<Time<Real>>,
    player: Option<Res<PlayerSpace>>,
    editor: Res<SceneEditor>,
    actors: Query<(&ActorId, &GlobalTransform), Without<Panel>>,
    viewer: Query<&GlobalTransform, (With<WorldCamera>, Without<Panel>)>,
    mut panels: Query<(&mut Panel, &mut Transform, &mut GlobalTransform)>,
) {
    let player = player.as_deref().or(editor.mannequin.as_ref());
    for (mut panel, mut transform, mut global) in &mut panels {
        if editor.dragged_screen(&edit::screen_id(&panel.key)) {
            // The pointer has it.
            *global = GlobalTransform::from(*transform);
            continue;
        }
        let base = match (panel.space.on, player) {
            (UiPlace::World, _) => Some(Transform::IDENTITY),
            (UiPlace::Actor, _) => {
                actors
                    .iter()
                    .find(|(id, _)| id.0 == panel.space.actor)
                    .map(|(_, at)| {
                        let (_, rotation, translation) = at.to_scale_rotation_translation();
                        Transform::from_translation(translation).with_rotation(rotation)
                    })
            }
            (UiPlace::Head, Some(player)) if panel.space.follow => {
                let rest = follow(panel.rest, &player.head, time.delta_secs());
                panel.rest = Some(rest);
                Some(
                    player.root
                        * Transform::from_translation(rest.at)
                            .with_rotation(Quat::from_rotation_y(rest.yaw)),
                )
            }
            (UiPlace::Head, Some(player)) => Some(player.root * player.head),
            (UiPlace::LeftHand, Some(player)) => Some(player.root * player.left.grip),
            (UiPlace::RightHand, Some(player)) => Some(player.root * player.right.grip),
            _ => None,
        };
        let Some(base) = base else {
            continue;
        };
        panel.base = base;
        let viewer = viewer.iter().next().map(GlobalTransform::translation);
        // Let go of a moment ago, it waits where it is for the project to say so.
        let space = editor.landed_screen(&panel.key).unwrap_or(&panel.space);
        let at = stand(space, &base, viewer);
        if *transform != at {
            *transform = at;
            // Propagation is done for this frame, and nothing hangs off it.
            *global = GlobalTransform::from(at);
        }
    }
}

fn stand(space: &UiSpace, base: &Transform, viewer: Option<Vec3>) -> Transform {
    let [x, y, z] = space.rotation.map(f32::to_radians);
    let mut at = *base
        * Transform::from_translation(Vec3::from_array(space.position))
            .with_rotation(Quat::from_euler(EulerRot::XYZ, x, y, z));
    if space.face_player
        && let Some(viewer) = viewer
        && let Ok(away) = Dir3::new(at.translation - viewer)
    {
        at.look_to(away, Vec3::Y);
    }
    let [width, height] = space.size();
    // A curve comes as far forward as it is wide.
    let depth = space.bend().map_or(1.0, |_| width);
    at.scale = Vec3::new(width, height, depth);
    at
}

/// Where `ray` meets the front of a panel standing `at`: how far along, and
/// the spot as a fraction of the panel from its top left, past 0..1 off it.
fn strike(ray: Ray3d, at: &Transform, bend: Option<f32>) -> Option<(f32, Vec2)> {
    let back = at.rotation.inverse();
    let from = back * (ray.origin - at.translation) / at.scale;
    let along = back * *ray.direction / at.scale;
    let Some(bend) = bend else {
        // The front faces +Z.
        if along.z > -1e-4 || from.z <= 0.0 {
            return None;
        }
        let reach = -from.z / along.z;
        let spot = (from + along * reach).truncate();
        return Some((reach, Vec2::new(spot.x + 0.5, 0.5 - spot.y)));
    };
    // Round the axis it bends about, seen from above. Only the way out of
    // that circle meets the front.
    let radius = 1.0 / bend;
    let (from2, along2) = (from.xz() - Vec2::new(0.0, radius), along.xz());
    let a = along2.length_squared();
    let b = from2.dot(along2);
    let inside = b * b - a * (from2.length_squared() - radius * radius);
    if a < 1e-8 || inside < 0.0 {
        return None;
    }
    let reach = (inside.sqrt() - b) / a;
    if reach <= 0.0 {
        return None;
    }
    let out = from2 + along2 * reach;
    let turn = out.x.atan2(-out.y) / bend;
    Some((
        reach,
        Vec2::new(turn + 0.5, 0.5 - (from.y + along.y * reach)),
    ))
}

/// What stands between whoever points and what they point at.
#[derive(SystemParam)]
pub struct Walls<'w, 's> {
    engine: NonSend<'w, Engine>,
    queries: QueryAccess<'w, 's>,
    held: Option<Res<'w, HeldNow>>,
}

impl Walls<'_, '_> {
    /// Whether something solid is nearer than `reach` along `ray`. The
    /// players, what a hand holds or wears and the actor the panel is on
    /// aren't in the way.
    fn between(&self, ray: Ray3d, reach: f32, space: &UiSpace) -> bool {
        let request = QueryRequest::Ray {
            from: ray.origin.to_array(),
            to: ray.get_point((reach - 0.02).max(0.0)).to_array(),
            all: true,
        };
        let filter = QueryFilter {
            triggers: TriggerPolicy::Ignore,
            ..QueryFilter::default()
        };
        let engine = &*self.engine;
        let hits = self.queries.scope(engine.contact_ticks, || {
            query::dispatch(&request, &filter, 16).hits
        });
        let theirs = |id: &str| {
            id == space.actor
                || self
                    .held
                    .as_ref()
                    .is_some_and(|held| held.actors().any(|held| held == id))
                || engine.actor(id).is_some_and(|actor| {
                    let parts = &actor.components;
                    parts.character_controller().is_some()
                        || parts.vr_worn().is_some()
                        || parts.vr_player().is_some()
                })
        };
        hits.iter()
            .any(|hit| !theirs(&hit.actor) && !engine.parents_of(&hit.actor).any(theirs))
    }
}

/// Where the interface is being pointed at.
#[derive(Clone, Debug, PartialEq)]
pub struct PointAt {
    /// The panel, or [`FLAT`] for the window.
    pub panel: String,
    /// In the panel's interface pixels.
    pub logical: Vec2,
    /// In its texture's or the window's own pixels, as Bevy lays out boxes.
    pub physical: Vec2,
}

/// What a controller or the mouse points at on a panel, and the controller's
/// trigger. The flat mouse isn't in here.
#[derive(Resource, Default)]
#[cfg_attr(not(headset), allow(dead_code))]
pub struct Aimed {
    pub at: Option<PointAt>,
    /// The hand that points: the last to pull its trigger.
    pub hand: Hand,
    /// How far along the hand's ray the panel is.
    pub reach: f32,
    /// The pointing hand's ray in the world.
    pub ray: Option<Ray3d>,
    down: bool,
    was_down: bool,
    /// The panel a press started on, which keeps it until it lets go.
    grabbed: Option<String>,
    /// The trigger is the interface's until it lets go.
    pub claimed: bool,
    /// It points at a list, which that hand's stick scrolls.
    pub scrolls: bool,
}

#[cfg_attr(not(headset), allow(dead_code))]
impl Aimed {
    /// Whether the trigger was pulled this frame, and whether it is down.
    pub fn press(&self) -> (bool, bool) {
        (self.down && !self.was_down, self.down)
    }

    /// Typing isn't clicking: it leaves the input it types in alone.
    fn typing(&self) -> bool {
        let on = |key: &str| key == KEYBOARD;
        self.at.as_ref().is_some_and(|at| on(&at.panel)) || self.grabbed.as_deref().is_some_and(on)
    }
}

type Boxes<'w, 's> = Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>;

/// The nearest panel with something clickable under `ray`. A `grabbed` one
/// answers wherever the ray crosses its plane, so a drag can leave its slider.
fn find(
    ray: Ray3d,
    grabbed: Option<&str>,
    panels: &Query<(&Panel, &Transform, &Visibility)>,
    manager: &UiManager,
    boxes: &Boxes,
    walls: &Walls,
) -> Option<(f32, PointAt)> {
    let mut struck: Vec<(f32, PointAt, &UiSpace)> = panels
        .iter()
        .filter(|(panel, _, seen)| panel.space.clickable && **seen != Visibility::Hidden)
        .filter(|(panel, ..)| grabbed.is_none_or(|key| key == panel.key))
        .filter_map(|(panel, at, _)| {
            let (reach, spot) = strike(ray, at, panel.make.bend)?;
            let inside = spot.cmpge(Vec2::ZERO).all() && spot.cmple(Vec2::ONE).all();
            if !inside && grabbed.is_none() {
                return None;
            }
            let physical = spot * panel.make.pixels.as_vec2();
            Some((
                reach,
                PointAt {
                    panel: panel.key.clone(),
                    logical: physical / panel.make.scale,
                    physical,
                },
                &panel.space,
            ))
        })
        .collect();
    struck.sort_by(|a, b| a.0.total_cmp(&b.0));
    let found = struck.into_iter().find(|(_, at, _)| {
        grabbed.is_some()
            || at.panel == KEYBOARD
            || manager
                .hit_on(&at.panel, at.physical, |node| {
                    crate::world::screen_rect(boxes, node.entity)
                })
                .is_some()
    });
    let (reach, at, space) = found?;
    // A wall stops a click like it stops the eye, but not a drag under way.
    let hidden = grabbed.is_none() && !space.on_top && walls.between(ray, reach, space);
    (!hidden).then_some((reach, at))
}

/// Points at panels with the mouse, where the flat interface has nothing
/// under it. A locked mouse points with the middle of the view.
pub fn aim_mouse(
    mut aimed: ResMut<Aimed>,
    headset: Option<Res<Headset>>,
    manager: Res<UiManager>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    preview: Option<Res<crate::preview::PreviewPointer>>,
    cameras: Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
    panels: Query<(&Panel, &Transform, &Visibility)>,
    boxes: Boxes,
    walls: Walls,
) {
    if headset.is_some() {
        return;
    }
    if !buttons.pressed(MouseButton::Left) {
        aimed.grabbed = None;
    }
    let found = (|| {
        let engine = &*walls.engine;
        if panels.is_empty() || !engine.running {
            return None;
        }
        let (camera, at) = cameras.iter().next()?;
        let cursor = if engine.wants_cursor_locked {
            camera.logical_viewport_size()? * 0.5
        } else {
            let flat = flat_pointer(preview.as_deref(), windows.iter().next())?;
            let over = manager.hit_on(FLAT, flat.physical, |node| {
                crate::world::screen_rect(&boxes, node.entity)
            });
            if over.is_some() && aimed.grabbed.is_none() {
                return None;
            }
            flat.logical
        };
        let ray = camera.viewport_to_world(at, cursor).ok()?;
        find(
            ray,
            aimed.grabbed.as_deref(),
            &panels,
            &manager,
            &boxes,
            &walls,
        )
    })();
    let at = found.map(|(_, at)| at);
    if buttons.just_pressed(MouseButton::Left) {
        aimed.grabbed = at.as_ref().map(|at| at.panel.clone());
    }
    if aimed.at != at {
        aimed.at = at;
    }
}

/// Points at panels with a controller. Runs before the controllers become a
/// gamepad, so a trigger pulled on a button doesn't fire the gun too.
#[cfg_attr(not(headset), allow(dead_code))]
pub fn aim_hands(
    mut aimed: ResMut<Aimed>,
    player: Res<PlayerSpace>,
    manager: Res<UiManager>,
    panels: Query<(&Panel, &Transform, &Visibility)>,
    boxes: Boxes,
    walls: Walls,
) {
    let aimed = &mut *aimed;
    // Lets go later than it takes hold, so a resting finger doesn't chatter.
    let pulled = |hand: Hand, held: bool| player.hand(hand).trigger > if held { 0.4 } else { 0.6 };
    let other = aimed.hand.other();
    let still = aimed.down && pulled(aimed.hand, true);
    if !still && pulled(other, false) {
        aimed.hand = other;
        aimed.down = false;
        aimed.claimed = false;
        aimed.grabbed = None;
    }
    let hand = player.hand(aimed.hand);
    aimed.was_down = aimed.down;
    aimed.down = pulled(aimed.hand, aimed.was_down);
    let ray = player.root * hand.aim;
    aimed.ray = hand.tracked.then(|| Ray3d {
        origin: ray.translation,
        direction: ray.forward(),
    });
    let found = aimed.ray.and_then(|ray| {
        find(
            ray,
            aimed.grabbed.as_deref(),
            &panels,
            &manager,
            &boxes,
            &walls,
        )
    });
    if aimed.down && !aimed.was_down {
        aimed.claimed = found.is_some();
        aimed.grabbed = found.as_ref().map(|(_, at)| at.panel.clone());
    }
    if let Some((reach, _)) = &found {
        aimed.reach = *reach;
    }
    aimed.at = found.map(|(_, at)| at);
    aimed.scrolls = aimed.at.as_ref().is_some_and(|at| {
        manager
            .hit_on(&at.panel, at.physical, |node| {
                crate::world::screen_rect(&boxes, node.entity)
            })
            .is_some_and(|hit| manager.scroll_owner(&hit.spec.id).is_some())
    });
    if !aimed.down && !aimed.was_down {
        // Kept through the frame it lets go, which is when a click ends.
        aimed.claimed = false;
        aimed.grabbed = None;
    }
}

/// The mouse, or the editor preview's stand-in for it, on the window.
fn flat_pointer(
    preview: Option<&crate::preview::PreviewPointer>,
    window: Option<&Window>,
) -> Option<PointAt> {
    let logical = preview
        .filter(|pointer| crate::preview::pointer_live(pointer))
        .and_then(|pointer| pointer.pos)
        .or_else(|| window.and_then(Window::cursor_position))?;
    Some(PointAt {
        panel: FLAT.into(),
        logical,
        // Boxes are laid out in physical pixels, the cursor reads logical.
        physical: logical * window.map_or(1.0, Window::scale_factor),
    })
}

/// What points at the interface and clicks it: the mouse on the window or on
/// a panel, or a VR controller.
#[derive(SystemParam)]
pub struct UiPointer<'w, 's> {
    aimed: Option<Res<'w, Aimed>>,
    headset: Option<Res<'w, Headset>>,
    preview: Option<Res<'w, crate::preview::PreviewPointer>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
}

impl UiPointer<'_, '_> {
    pub fn at(&self) -> Option<PointAt> {
        let aimed = self.aimed.as_ref().and_then(|aimed| aimed.at.clone());
        if aimed.is_some() || self.headset.is_some() {
            return aimed;
        }
        flat_pointer(self.preview.as_deref(), self.windows.iter().next())
    }

    /// Somebody is using it, even with the window's own focus elsewhere.
    pub fn attended(&self) -> bool {
        self.headset.is_some()
            || self
                .preview
                .as_ref()
                .is_some_and(|pointer| crate::preview::pointer_live(pointer))
    }

    /// A controller's ray into the world, which picks what a mouse would.
    pub fn hand_ray(&self) -> Option<Ray3d> {
        self.headset.as_ref()?;
        self.aimed.as_ref()?.ray
    }

    fn trigger(&self) -> Option<&Aimed> {
        self.headset.as_ref()?;
        self.aimed.as_deref()
    }

    pub fn pressed(&self) -> bool {
        self.trigger().map_or_else(
            || self.buttons.pressed(MouseButton::Left),
            |a| a.down && !a.typing(),
        )
    }

    pub fn just_pressed(&self) -> bool {
        self.trigger().map_or_else(
            || self.buttons.just_pressed(MouseButton::Left),
            |a| a.press().0 && !a.typing(),
        )
    }

    pub fn just_released(&self) -> bool {
        self.trigger().map_or_else(
            || self.buttons.just_released(MouseButton::Left),
            |a| !a.down && a.was_down && !a.typing(),
        )
    }
}

/// `put screen on`, `turn screen` and `make screen wide`.
fn apply_verbs(
    effects: Res<PendingEffects>,
    engine: NonSend<Engine>,
    mut manager: ResMut<UiManager>,
) {
    if !engine.running {
        return;
    }
    const VERBS: [&str; 4] = [
        "place_screen",
        "attach_screen",
        "turn_screen",
        "size_screen",
    ];
    for verb in VERBS {
        for (by, args) in crate::verbs::calls(&effects, verb) {
            let screen = args.first().and_then(|a| a.as_str()).unwrap_or_default();
            let number = |i: usize| args.get(i).and_then(|a| a.as_f64()).unwrap_or(0.0) as f32;
            let word = |i: usize| args.get(i).and_then(|a| a.as_str()).unwrap_or_default();
            let found = manager.set_space(screen, |space| match verb {
                "place_screen" => {
                    space.on = UiPlace::parse(word(1)).unwrap_or_default();
                    space.position = [number(2), number(3), number(4)];
                }
                "attach_screen" => {
                    space.on = UiPlace::Actor;
                    space.actor = word(1).to_string();
                    space.position = [number(2), number(3), number(4)];
                }
                "turn_screen" => space.rotation = [number(1), number(2), number(3)],
                _ => space.width = number(1),
            });
            if !found {
                crate::bridge::send(&RuntimeMessage::Error {
                    actor: by.to_string(),
                    message: format!(
                        "this scene draws no screen called \"{screen}\": add it to the scene's Screens"
                    ),
                });
            }
        }
    }
}

/// A root node's box and scale for a canvas `size` big, by the document's
/// safe area and scale mode.
pub fn fit(manager: &UiManager, size: Vec2, insets: [f32; 4]) -> (Node, f32, Vec2) {
    let [left, top, right, bottom] =
        blockloom_core::ui::effective_safe_area(manager.document.safe_area, insets);
    let available = (size - Vec2::new(left + right, top + bottom)).max(Vec2::ONE);
    let reference = Vec2::from_array(manager.document.reference_size).max(Vec2::ONE);
    let scale = if manager.document.scale == blockloom_core::ui::UiScale::ScaleWithSize {
        (available / reference).min_element().max(0.01)
    } else {
        1.0
    };
    let logical = available / scale;
    let node = Node {
        position_type: PositionType::Absolute,
        width: Val::Px(logical.x),
        height: Val::Px(logical.y),
        left: Val::Px(left + (scale - 1.0) * logical.x * 0.5),
        top: Val::Px(top + (scale - 1.0) * logical.y * 0.5),
        ..default()
    };
    (node, scale, logical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_only_skips_textures_for_panels_outside_both_views() {
        let mut app = App::new();
        app.add_systems(Last, skip_unseen_panels);
        let mut views = Vec::new();
        for (key, seen) in [
            ("world", ViewVisibility::HIDDEN),
            ("wrist", ViewVisibility::VISIBLE),
            (FLAT, ViewVisibility::HIDDEN),
            (KEYBOARD, ViewVisibility::HIDDEN),
        ] {
            let camera = app.world_mut().spawn(Camera::default()).id();
            let panel = app
                .world_mut()
                .spawn((
                    Panel {
                        key: key.into(),
                        camera,
                        space: space(),
                        root: None,
                        rest: None,
                        base: Transform::IDENTITY,
                        make: Make {
                            pixels: UVec2::ONE,
                            scale: 1.0,
                            bend: None,
                            on_top: false,
                        },
                    },
                    seen,
                ))
                .id();
            views.push((camera, panel));
        }
        app.update();
        for (index, &(camera, _)) in views.iter().enumerate() {
            assert_eq!(
                app.world().get::<Camera>(camera).unwrap().is_active,
                index != 0
            );
        }
        let (camera, panel) = views[0];
        app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = true;
        app.world_mut()
            .entity_mut(panel)
            .insert(ViewVisibility::VISIBLE);
        app.update();
        assert!(app.world().get::<Camera>(camera).unwrap().is_active);
    }

    fn space() -> UiSpace {
        UiSpace {
            on: UiPlace::World,
            position: [0.0, 1.0, -2.0],
            width: 2.0,
            resolution: [200, 100],
            ..UiSpace::default()
        }
    }

    fn ray(from: Vec3, to: Vec3) -> Ray3d {
        Ray3d {
            origin: from,
            direction: Dir3::new(to - from).unwrap(),
        }
    }

    #[test]
    fn a_curved_panel_is_hit_along_its_curve() {
        let space = UiSpace {
            curve: 90.0,
            ..space()
        };
        let at = stand(&space, &Transform::IDENTITY, None);
        let bend = space.bend();
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let (reach, spot) = strike(ray(eye, Vec3::new(0.0, 1.0, -2.0)), &at, bend).unwrap();
        assert!((reach - 2.0).abs() < 1e-4);
        assert!(spot.abs_diff_eq(Vec2::splat(0.5), 1e-4));
        // Every corner of its mesh is where a ray at it says it is.
        let mesh = bent(bend.unwrap());
        let corners = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap();
        let corners = corners.as_float3().unwrap();
        let [first, last] = [corners[0], corners[corners.len() - 1]].map(Vec3::from);
        let left = at.transform_point(first);
        assert!(left.z > -2.0 + 0.3 && left.x < -0.8, "{left}");
        let (_, spot) = strike(ray(eye, left), &at, bend).unwrap();
        assert!(spot.abs_diff_eq(Vec2::ZERO, 1e-3), "{spot}");
        let (_, spot) = strike(ray(eye, at.transform_point(last)), &at, bend).unwrap();
        assert!(spot.abs_diff_eq(Vec2::ONE, 1e-3), "{spot}");
        assert!(
            strike(ray(eye, Vec3::new(0.0, 1.0, 5.0)), &at, bend)
                .is_none_or(|(_, s)| s.x > 1.0 || s.x < 0.0)
        );
    }

    #[test]
    fn a_ray_lands_on_the_panels_front_in_its_own_pixels() {
        let at = stand(&space(), &Transform::IDENTITY, None);
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let (reach, spot) = strike(ray(eye, Vec3::new(0.0, 1.0, -2.0)), &at, None).unwrap();
        assert!((reach - 2.0).abs() < 1e-5);
        assert!(spot.abs_diff_eq(Vec2::splat(0.5), 1e-5));
        // The top left corner is a metre left and half a metre up.
        let (_, corner) = strike(ray(eye, Vec3::new(-1.0, 1.5, -2.0)), &at, None).unwrap();
        assert!(corner.abs_diff_eq(Vec2::ZERO, 1e-5));
        // From behind, and pointing away, it isn't there.
        assert!(
            strike(
                ray(Vec3::new(0.0, 1.0, -4.0), Vec3::new(0.0, 1.0, -2.0)),
                &at,
                None,
            )
            .is_none()
        );
        assert!(strike(ray(eye, Vec3::new(0.0, 1.0, 5.0)), &at, None).is_none());
    }

    #[test]
    fn a_panel_rides_what_it_is_on() {
        let actor = Transform::from_xyz(5.0, 0.0, 0.0)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        let at = stand(&space(), &actor, None);
        // Two metres along the actor's -Z, which now points along -X.
        assert!(at.translation.abs_diff_eq(Vec3::new(3.0, 1.0, 0.0), 1e-5));
        assert!((at.rotation * Vec3::Z).abs_diff_eq(Vec3::X, 1e-5));
        assert_eq!(at.scale, Vec3::new(2.0, 1.0, 1.0));
    }

    #[test]
    fn a_panel_that_faces_the_player_shows_them_its_front() {
        let turning = UiSpace {
            face_player: true,
            ..space()
        };
        let viewer = Vec3::new(4.0, 1.0, 2.0);
        let at = stand(&turning, &Transform::IDENTITY, Some(viewer));
        let towards = (viewer - at.translation).normalize();
        assert!((at.rotation * Vec3::Z).abs_diff_eq(towards, 1e-5));
        assert!(strike(ray(viewer, at.translation), &at, None).is_some());
    }

    #[test]
    fn a_following_panel_waits_then_comes_along() {
        let look =
            |yaw: f32| Transform::from_xyz(0.0, 1.6, 0.0).with_rotation(Quat::from_rotation_y(yaw));
        let first = follow(None, &look(0.0), 0.0);
        // A glance leaves it where it is.
        let glance = follow(Some(first), &look(0.3), 0.1);
        assert_eq!(glance.yaw, 0.0);
        // A turn past the back of the circle brings it the short way round.
        let mut rest = Some(Rest { yaw: 3.0, ..first });
        for _ in 0..200 {
            rest = Some(follow(rest, &look(-2.5), 1.0 / 60.0));
        }
        let rest = rest.unwrap();
        assert!(!rest.moving);
        assert!(
            (rest.yaw - (std::f32::consts::TAU - 2.5)).abs() < 0.05,
            "{rest:?}"
        );
    }

    #[test]
    fn a_screen_without_its_place_is_flat() {
        let on = |on| UiSpace { on, ..space() };
        assert!(on_panel(&on(UiPlace::World), false));
        assert!(on_panel(&on(UiPlace::Actor), false));
        assert!(!on_panel(&on(UiPlace::LeftHand), false));
        assert!(on_panel(&on(UiPlace::LeftHand), true));
        assert!(!on_panel(&on(UiPlace::Window), true));
    }
}

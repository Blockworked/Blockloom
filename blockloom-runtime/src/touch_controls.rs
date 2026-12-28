//! On-screen touch controls for the player: a stick and buttons for whatever
//! `blockloom_core::touch_controls` says the game reads, and the widgets a
//! game's own interface makes into controls, which replace them.
//!
//! `blockloom_ui::touch` follows the fingers and lays the controls out. This
//! feeds it Bevy's touches, presses the keys it holds and draws it.

use crate::engine::{Engine, SceneDocument};
use crate::ui::{DeviceInsets, UiManager};
use crate::world::{WorldCamera, key_code, key_name};
use bevy::a11y::AccessibilityNode;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseMotion;
use bevy::input::touch::{TouchInput, TouchPhase, Touches};
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform, UiScale};
use bevy::window::{PrimaryWindow, WindowFocused};
use blockloom_core::touch_controls::Controls;
use blockloom_core::ui::{UiKind, UiTouch};
use blockloom_ui::accesskit::{Node as Spoken, Role};
use blockloom_ui::touch::{
    self, ART, BORDER, EDGE, FILL, INK, LIT, MOUSE, Needs, Room, Showing, Taker, Thumbs, Widgets,
    font_size, knob, track,
};
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::Path;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
mod lobby;

#[derive(Resource, Default)]
pub struct TouchControls {
    thumbs: Thumbs,
    needs: Needs,
    /// Draw controls the game has none of its own for.
    automatic: bool,
    /// How many keys the editor's view held last frame.
    view_keys: usize,
    /// Touch is what the player is using.
    wanted: bool,
    /// The window lost focus, so the fingers are somebody else's.
    away: bool,
    /// The keys these controls hold down on the keyboard.
    codes: Vec<KeyCode>,
    menu_touches: HashMap<u64, bool>,
    pub(crate) menu_open: bool,
    /// Also consume the press that closed the menu.
    pub(crate) menu_keyboard: bool,
}

impl Deref for TouchControls {
    type Target = Thumbs;

    fn deref(&self) -> &Thumbs {
        &self.thumbs
    }
}

impl DerefMut for TouchControls {
    fn deref_mut(&mut self) -> &mut Thumbs {
        &mut self.thumbs
    }
}

impl TouchControls {
    pub fn claims(&self, id: u64) -> bool {
        self.menu_touches.contains_key(&id) || self.thumbs.claims(id)
    }
    pub fn overlays(&self, id: u64) -> bool {
        self.menu_touches.contains_key(&id) || self.thumbs.overlays(id)
    }
    /// Whether the controls hold this key.
    pub fn holds(&self, key: KeyCode) -> bool {
        self.codes.contains(&key)
    }

    /// Puts what the fingers hold onto the keyboard.
    fn type_held(&mut self, keyboard: &mut ButtonInput<KeyCode>) {
        self.thumbs.press();
        let keys = self.thumbs.keys.iter();
        let codes: Vec<KeyCode> = keys.filter_map(|key| key_code(key)).collect();
        for code in self.codes.iter().filter(|code| !codes.contains(code)) {
            keyboard.release(*code);
        }
        for code in &codes {
            keyboard.press(*code);
        }
        self.codes = codes;
    }
}

// ─── Systems ─────────────────────────────────────────────────────────────────

/// Adds the controls to a world a player looks at. A game's own work
/// everywhere; the editor's preview has a keyboard, so it gets no automatic
/// ones.
pub(crate) fn register(app: &mut App) {
    let asked = std::env::var("BLOCKLOOM_TOUCH_CONTROLS").is_ok_and(|v| v.trim() == "1");
    let automatic = asked || !crate::bridge::attached();
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    if automatic {
        lobby::register(app);
    }
    app.insert_resource(TouchControls {
        automatic,
        needs: Needs::new(automatic),
        wanted: asked || starts_with_touch(),
        ..default()
    })
    .add_message::<TouchInput>()
    .add_systems(
        Update,
        (follow, draw)
            .chain()
            .after(crate::world::rebuild_world)
            .before(crate::ui_systems::canvas),
    );
}

/// Whether this device is one people touch, before anyone has.
#[cfg(not(target_arch = "wasm32"))]
fn starts_with_touch() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

#[cfg(target_arch = "wasm32")]
fn starts_with_touch() -> bool {
    web_sys::window()
        .and_then(|window| window.match_media("(pointer: coarse)").ok().flatten())
        .is_some_and(|query| query.matches())
}

/// Android can say there is no touch screen at all, as on a television.
#[cfg(target_os = "android")]
pub(crate) fn no_touch_screen(mut thumbs: Option<ResMut<TouchControls>>) {
    use bevy_android::android_activity::ndk::configuration::Touchscreen;
    if let Some(app) = bevy_android::ANDROID_APP.get()
        && app.config().touchscreen() == Touchscreen::NoTouch
        && let Some(thumbs) = thumbs.as_mut()
    {
        thumbs.wanted = false;
    }
}

type Boxes<'w, 's> = Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>;

/// The game's interface where Bevy laid it out, `scale` physical pixels to
/// the unit.
struct Laid<'a, 'w, 's> {
    manager: &'a UiManager,
    boxes: &'a Boxes<'w, 's>,
    scale: f32,
}

impl Widgets for Laid<'_, '_, '_> {
    fn ids(&self) -> &[String] {
        self.manager.ids()
    }

    fn kind(&self, id: &str) -> Option<UiKind> {
        self.manager.get(id).map(|node| node.kind)
    }

    fn touch(&self, id: &str) -> Option<&UiTouch> {
        self.manager.get(id).map(|node| &node.touch)
    }

    fn place(&self, id: &str) -> Option<touch::Rect> {
        let node = self.manager.get(id)?;
        let place = crate::world::screen_rect(self.boxes, node.entity)?;
        Some(touch::Rect {
            min: place.min / self.scale,
            max: place.max / self.scale,
        })
    }

    fn answers(&self, id: &str) -> bool {
        self.manager.answers(id)
    }

    fn under(&self, at: Vec2) -> Vec<String> {
        let place = |node: &crate::ui::UiNode| crate::world::screen_rect(self.boxes, node.entity);
        let hit = self.manager.hit(at * self.scale, place);
        hit.map_or(Vec::new(), |node| self.manager.bubble(&node.spec.id))
    }
}

/// Moves each stick widget's knob with its finger.
fn push_knobs(thumbs: &Thumbs, manager: &mut UiManager, boxes: &Boxes, scale: f32) {
    let canvas = match manager.canvas_scale {
        // Not laid out yet.
        unset if unset <= 0.0 => 1.0,
        set => set,
    };
    let laid = Laid {
        manager,
        boxes,
        scale,
    };
    let parent = |id: &str| manager.get(id).map(|node| node.parent.clone());
    for (knob, push) in thumbs.knobs(&laid, parent, canvas) {
        if let Some(node) = manager.get_mut(&knob)
            && node.push != push
        {
            node.push = push;
            node.dirty = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn follow(
    mut thumbs: ResMut<TouchControls>,
    engine: NonSend<Engine>,
    mut manager: ResMut<UiManager>,
    (mut keyboard, mouse): (ResMut<ButtonInput<KeyCode>>, Res<ButtonInput<MouseButton>>),
    known: Res<Touches>,
    (mut touches, mut typed, mut focus, mut rebuilt): (
        MessageReader<TouchInput>,
        MessageReader<KeyboardInput>,
        MessageReader<WindowFocused>,
        MessageReader<crate::module::WorldRebuilt>,
    ),
    mut motion: MessageWriter<MouseMotion>,
    pads: Query<&Gamepad>,
    (preview, view_keys): (
        Option<Res<crate::preview::PreviewPointer>>,
        Option<Res<crate::preview::PreviewKeys>>,
    ),
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
    (insets, ui_scale, headset): (
        Option<Res<DeviceInsets>>,
        Option<Res<UiScale>>,
        Option<Res<crate::xr::Headset>>,
    ),
    cameras: Query<&Camera, With<WorldCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    boxes: Boxes,
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))] link: Option<
        Res<crate::server::Following>,
    >,
) {
    let thumbs = &mut *thumbs;
    thumbs.next_frame();

    // What the game reads, from its blocks and then from what runs.
    let input = &engine.project.settings.input;
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    let guest = link
        .as_deref()
        .and_then(|link| link.remote_player())
        .and_then(|number| number.checked_sub(1));
    #[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
    let guest = None;
    let changed = thumbs.needs.guest() != guest;
    if changed {
        thumbs.let_go();
    }
    if rebuilt.read().count() > 0 || changed {
        let actors = engine.project.actors.iter().chain(engine.spawned.values());
        thumbs.needs.enter_as(actors, input, guest);
    }
    thumbs.needs.follow(input);

    // Whichever device was used last decides whether they show.
    let typing = manager.focus().is_some();
    for key in typed.read() {
        if key.state == ButtonState::Pressed && !typing && key_name(&key.key_code).is_some() {
            thumbs.wanted = false;
            // It is the real key's now, to release when that comes up.
            thumbs.codes.retain(|held| *held != key.key_code);
        }
    }
    // The editor's view hands keys over without a message.
    let view_keys = view_keys.map_or(0, |keys| keys.held.len());
    if view_keys > thumbs.view_keys && !typing {
        thumbs.wanted = false;
    }
    thumbs.view_keys = view_keys;
    // Only the sticks: a trigger can rest at -1.
    if pads.iter().any(|pad| {
        pad.get_just_pressed().next().is_some()
            || pad.left_stick().length() > 0.5
            || pad.right_stick().length() > 0.5
    }) {
        thumbs.wanted = false;
    }
    // Nobody can touch a screen they can't see, though a Quest is an Android
    // device and its browser says it has one.
    if headset.is_some() {
        thumbs.wanted = false;
    }
    for event in focus.read() {
        thumbs.away = !event.focused;
    }
    let away = thumbs.away || preview.as_ref().is_some_and(|p| p.focus == Some(false));
    if away {
        thumbs.let_go();
    }
    // An interface shown while nothing runs is one being designed.
    manager.show_touch_only(thumbs.wanted || !engine.running);

    // A child of the editor draws to an image, not a window.
    let target = cameras
        .iter()
        .next()
        .and_then(|c| c.computed.target_info.clone());
    let ui = ui_scale.map_or(1.0, |s| s.0.max(0.01));
    let window = windows.iter().next();
    let screen = match (&target, window) {
        (Some(target), _) => Some((target.physical_size.as_vec2(), target.scale_factor)),
        (None, Some(window)) => Some((window.physical_size().as_vec2(), window.scale_factor())),
        (None, None) => None,
    };
    let density = screen.map_or(1.0, |(_, density)| density);

    // A camera made this frame has no size yet: keep the last one.
    let size = screen.map_or(thumbs.room.size, |(pixels, density)| {
        pixels / (density * ui).max(0.01)
    });
    let room = Room {
        size,
        insets: insets.map_or([0.0; 4], |i| i.0.map(|side| side / ui)),
    };
    let laid = Laid {
        manager: &manager,
        boxes: &boxes,
        scale: density * ui,
    };
    let showing = Showing {
        off: !engine.running || away || workbench.is_some_and(|w| w.is_fenced()),
        automatic: thumbs.wanted && thumbs.automatic && !typing,
        paused: engine.paused,
        dialog: manager.swallows_world_clicks(),
    };
    let TouchControls {
        thumbs: on_screen,
        needs,
        ..
    } = thumbs;
    on_screen.arrange(&laid, &needs.full, input, showing, room);

    for touch in touches.read() {
        if thumbs.menu_touches.contains_key(&touch.id) {
            thumbs.forget(touch.id);
            continue;
        }
        let at = touch.position / ui;
        match touch.phase {
            TouchPhase::Started => {
                thumbs.wanted = true;
                match thumbs.taker(&laid, at) {
                    Some(Taker::Own(own)) => thumbs.land_own(touch.id, own, at),
                    Some(Taker::Widget) => thumbs.forget(touch.id),
                    None => {
                        if !thumbs.land(touch.id, at) {
                            thumbs.look_with(touch.id, at);
                        }
                    }
                }
            }
            TouchPhase::Moved => {
                if let Some(delta) = thumbs.drag(touch.id, at) {
                    motion.write(MouseMotion { delta });
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => thumbs.lift(touch.id),
        }
    }
    // The mouse works the game's own controls too, to try them on a desktop.
    let pointer = preview
        .as_ref()
        .filter(|p| crate::preview::pointer_live(p))
        .and_then(|p| p.pos)
        .or_else(|| window.and_then(Window::cursor_position))
        .filter(|_| !engine.wants_cursor_locked)
        .map(|at| at * window.map_or(1.0, Window::scale_factor) / (density * ui));
    if let Some(at) = pointer {
        if mouse.just_pressed(MouseButton::Left)
            && let Some(Taker::Own(own)) = thumbs.taker(&laid, at)
        {
            thumbs.land_own(MOUSE, own, at);
        }
        thumbs.drag(MOUSE, at);
    }
    if !mouse.pressed(MouseButton::Left) {
        thumbs.lift(MOUSE);
    }
    push_knobs(thumbs, &mut manager, &boxes, density * ui);
    // The sensors read `Touches`, which can run a frame behind the messages.
    thumbs.keep_claims(|id| known.get_pressed(id).is_some() || known.just_pressed(id));
    thumbs.type_held(&mut keyboard);
}

// ─── Drawing ─────────────────────────────────────────────────────────────────

#[derive(Component)]
struct Overlay;

/// The part of a control that lights and moves with a finger.
#[derive(Component)]
struct Part(touch::Part);

fn paint([r, g, b, a]: [f32; 4]) -> Color {
    Color::srgba(r, g, b, a)
}

fn boxed(place: touch::Rect, radius: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(place.min.x),
        top: Val::Px(place.min.y),
        width: Val::Px(place.width()),
        height: Val::Px(place.height()),
        border: UiRect::all(Val::Px(BORDER)),
        border_radius: BorderRadius::all(Val::Px(radius)),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

/// A control's picture and whether it has loaded.
type Art = HashMap<String, (Handle<Image>, bool)>;

/// What the overlay was last drawn from.
#[derive(Default)]
struct Drawn {
    revision: u32,
    face: Option<Handle<Font>>,
    art: Art,
}

/// Follows the pictures the controls want. Answers whether one arrived, so a
/// missing file leaves the words in its place.
fn load_art(art: &mut Art, shown: &Controls, server: &AssetServer, dir: Option<&Path>) -> bool {
    let sticks = shown.sticks.iter().map(|stick| &stick.image);
    let wanted: Vec<&String> = shown
        .buttons
        .iter()
        .map(|button| &button.image)
        .chain(sticks)
        .filter(|path| !path.is_empty())
        .collect();
    art.retain(|path, _| wanted.contains(&path));
    let mut news = false;
    for path in wanted {
        let (handle, had) = art.entry(path.clone()).or_insert_with(|| {
            let handle = server.load(crate::world::asset_path(dir, path));
            (handle, false)
        });
        let has = server.is_loaded(&*handle);
        news |= *had != has;
        *had = has;
    }
    news
}

/// A picture `size` across at its longer side, kept from screen readers: the
/// control around it carries the name.
fn picture(image: &Handle<Image>, pixels: Vec2, size: f32) -> impl Bundle {
    let fit = pixels.max(Vec2::ONE) * (size / pixels.max_element().max(1.0));
    let mut spoken = Spoken::new(Role::Image);
    spoken.set_hidden();
    (
        ImageNode::new(image.clone()),
        Node {
            width: Val::Px(fit.x),
            height: Val::Px(fit.y),
            ..default()
        },
        AccessibilityNode::from(spoken),
    )
}

/// What a screen reader calls a control.
fn named(role: Role, label: &str) -> AccessibilityNode {
    let mut spoken = Spoken::new(role);
    spoken.set_label(label);
    AccessibilityNode::from(spoken)
}

/// Rebuilds the overlay when the controls change, and moves and lights it
/// as fingers do.
#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    thumbs: Res<TouchControls>,
    mut fonts: Option<ResMut<Assets<Font>>>,
    (server, images, document): (
        Option<Res<AssetServer>>,
        Option<Res<Assets<Image>>>,
        Option<Res<SceneDocument>>,
    ),
    overlays: Query<Entity, With<Overlay>>,
    mut parts: Query<(&Part, &mut Node, &mut BackgroundColor)>,
    mut drawn: Local<Drawn>,
) {
    let drawn = &mut *drawn;
    let dir = document.as_ref().and_then(|d| d.dir.as_deref());
    let news = server.is_some_and(|s| load_art(&mut drawn.art, &thumbs.shown, &s, dir));
    let art = |path: &String, size: f32| {
        let (handle, _) = drawn.art.get(path).filter(|(_, loaded)| *loaded)?;
        let pixels = images.as_ref()?.get(handle)?.size_f32();
        Some(picture(handle, pixels, size))
    };
    let place_of = |i: usize, tilt| knob(thumbs.places.sticks[i], tilt);
    if drawn.revision == thumbs.revision && !news {
        for (part, mut node, mut fill) in &mut parts {
            let (lit, tilt) = thumbs.pressed(part.0);
            let want = BackgroundColor(paint(match (lit, part.0) {
                (true, _) => LIT,
                (false, touch::Part::Knob(_)) => EDGE,
                (false, touch::Part::Button(_)) => FILL,
            }));
            if *fill != want {
                *fill = want;
            }
            if let touch::Part::Knob(i) = part.0 {
                let at = place_of(i, tilt).min;
                if (node.left, node.top) != (Val::Px(at.x), Val::Px(at.y)) {
                    (node.left, node.top) = (Val::Px(at.x), Val::Px(at.y));
                }
            }
        }
        return;
    }
    drawn.revision = thumbs.revision;
    for overlay in &overlays {
        commands.entity(overlay).despawn();
    }
    if thumbs.places.sticks.is_empty() && thumbs.places.buttons.is_empty() {
        return;
    }
    // The site's and the editor's face.
    if drawn.face.is_none()
        && let Some(fonts) = fonts.as_mut()
    {
        let face = include_bytes!("../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf");
        drawn.face = Some(fonts.add(Font::from_bytes(face.to_vec())));
    }
    let face = drawn.face.clone().unwrap_or_default();
    commands
        .spawn((
            Name::new("touch-controls"),
            Overlay,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            // Over the game's interface and under a scene transition.
            GlobalZIndex(45),
        ))
        .with_children(|overlay| {
            for (i, place) in thumbs.places.sticks.iter().enumerate() {
                let track = track(*place, &thumbs.shown.sticks[i]);
                let radius = track.width().min(track.height()) / 2.0;
                overlay.spawn((
                    boxed(track, radius),
                    BackgroundColor(paint(FILL)),
                    BorderColor::all(paint(EDGE)),
                    named(Role::Slider, &thumbs.shown.sticks[i].label),
                ));
                let knob = place_of(i, Vec2::ZERO);
                let mut drawn = overlay.spawn((
                    Part(touch::Part::Knob(i)),
                    Node {
                        border: UiRect::ZERO,
                        ..boxed(knob, knob.width() / 2.0)
                    },
                    BackgroundColor(paint(EDGE)),
                ));
                if let Some(art) = art(&thumbs.shown.sticks[i].image, knob.width() * ART) {
                    drawn.with_child(art);
                }
            }
            for (i, place) in thumbs.places.buttons.iter().enumerate() {
                let Some(place) = place else { continue };
                let button = &thumbs.shown.buttons[i];
                let mut drawn = overlay.spawn((
                    Part(touch::Part::Button(i)),
                    boxed(*place, place.height() / 2.0),
                    BackgroundColor(paint(FILL)),
                    BorderColor::all(paint(EDGE)),
                    named(Role::Button, &button.label),
                ));
                if let Some(art) = art(&button.image, place.height() * ART) {
                    drawn.with_child(art);
                    continue;
                }
                drawn.with_child((
                    Text::new(button.label.clone()),
                    TextFont {
                        font: face.clone().into(),
                        font_size: FontSize::Px(font_size(place.height())),
                        ..default()
                    },
                    TextLayout::justify(Justify::Center),
                    TextColor(paint(INK)),
                    Node {
                        max_width: Val::Percent(92.0),
                        ..default()
                    },
                ));
            }
        });
}

#[cfg(test)]
#[path = "touch_controls/tests.rs"]
mod tests;

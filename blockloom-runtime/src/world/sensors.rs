//! Publishing the sensor snapshot the reporter blocks and scripts read.

use super::*;
use bevy::ecs::system::SystemParam;
use blockloom_core::sense::{ActorSense, IdMap};

/// What an actor's snapshot reads off its entity.
type Sensed<'w, 's> = Query<
    'w,
    's,
    (
        &'static ActorId,
        &'static Transform,
        &'static Visibility,
        Option<&'static CustomComponents>,
        Option<&'static Gliding>,
        Option<&'static TweeningScale>,
        Option<&'static TweeningRotation>,
        Option<&'static TweeningColor>,
        Option<&'static AnimationPlayer>,
        Option<&'static PhysicsPose>,
        Option<&'static bevy_rapier2d::prelude::Velocity>,
        Option<&'static bevy_rapier3d::prelude::Velocity>,
        Option<&'static bevy_rapier2d::prelude::ReadMassProperties>,
        Option<&'static bevy_rapier3d::prelude::ReadMassProperties>,
    ),
>;

type SensedActor<'a> = (
    &'a ActorId,
    &'a Transform,
    &'a Visibility,
    Option<&'a CustomComponents>,
    Option<&'a Gliding>,
    Option<&'a TweeningScale>,
    Option<&'a TweeningRotation>,
    Option<&'a TweeningColor>,
    Option<&'a AnimationPlayer>,
    Option<&'a PhysicsPose>,
    Option<&'a bevy_rapier2d::prelude::Velocity>,
    Option<&'a bevy_rapier3d::prelude::Velocity>,
    Option<&'a bevy_rapier2d::prelude::ReadMassProperties>,
    Option<&'a bevy_rapier3d::prelude::ReadMassProperties>,
);

/// What a snapshot reads of an actor that only moved.
type Moved = (
    &'static ActorId,
    &'static Transform,
    Option<&'static PhysicsPose>,
    Option<&'static bevy_rapier2d::prelude::Velocity>,
    Option<&'static bevy_rapier3d::prelude::Velocity>,
);

/// The actors whose entity changed since the last tick, by what `Sensed`
/// reads. What the engine's own maps say is `Engine::take_dirt`.
#[derive(SystemParam)]
pub struct SenseChanges<'w, 's> {
    #[allow(clippy::type_complexity)]
    changed: Query<
        'w,
        's,
        Entity,
        (
            With<ActorId>,
            Or<(
                Changed<Visibility>,
                Changed<CustomComponents>,
                Changed<Gliding>,
                Changed<TweeningScale>,
                Changed<TweeningRotation>,
                Changed<TweeningColor>,
                Changed<AnimationPlayer>,
                Changed<bevy_rapier2d::prelude::ReadMassProperties>,
                Changed<bevy_rapier3d::prelude::ReadMassProperties>,
            )>,
        ),
    >,
    /// Who moved. In a busy world that is nearly everyone, so it has its own
    /// short way through.
    #[allow(clippy::type_complexity)]
    moved: Query<
        'w,
        's,
        (Entity, Moved),
        (
            With<ActorId>,
            Or<(
                Changed<Transform>,
                Changed<PhysicsPose>,
                Changed<bevy_rapier2d::prelude::Velocity>,
                Changed<bevy_rapier3d::prelude::Velocity>,
            )>,
        ),
    >,
    glides: RemovedComponents<'w, 's, Gliding>,
    scales: RemovedComponents<'w, 's, TweeningScale>,
    rotations: RemovedComponents<'w, 's, TweeningRotation>,
    colors: RemovedComponents<'w, 's, TweeningColor>,
    players: RemovedComponents<'w, 's, AnimationPlayer>,
    customs: RemovedComponents<'w, 's, CustomComponents>,
    bodies: (
        RemovedComponents<'w, 's, bevy_rapier2d::prelude::Velocity>,
        RemovedComponents<'w, 's, bevy_rapier3d::prelude::Velocity>,
    ),
    /// Who the snapshot last had touching something, and held up.
    touching: Local<'s, HashSet<String>>,
    grounded: Local<'s, HashSet<String>>,
    /// The document the snapshot was read from.
    document: Local<'s, u64>,
}

/// Samples authoritative actor state before the fixed-step schedulers. Only
/// actors something happened to are read again: most of a world stands still.
pub fn publish_simulation_actors(
    mut engine: NonSendMut<Engine>,
    dimension: Res<Dimension>,
    actors: Sensed,
    mut changes: SenseChanges,
    (particles, lights): (
        Option<Res<crate::vfx::ParticleSenses>>,
        Option<Res<crate::lights::LightsRun>>,
    ),
) {
    if !engine.running {
        return;
    }
    let none = crate::lights::LightsRun::default();
    let reading = Reading {
        mode: dimension.0,
        particles: particles.as_deref(),
        lights: lights.as_deref().unwrap_or(&none),
        renamed: Default::default(),
    };
    let dirt = engine.take_dirt();
    let engine = &*engine;
    let mut senses = blockloom_core::sense::take_actors();
    let everyone = actors.iter().len();
    let edited = std::mem::replace(&mut *changes.document, engine.document) != engine.document;
    let mut full = dirt.all || engine.senses_stale.take() || edited;
    let supported = engine.contacts.supported();
    if !full {
        let again = |entity: Entity, senses: &mut IdMap<ActorSense>| {
            if let Ok(actor) = actors.get(entity) {
                reading.refresh(engine, &actors, &supported, actor, senses);
            }
        };
        for id in &dirt.ids {
            match engine.entities.get(id) {
                Some(&entity) if actors.contains(entity) => again(entity, &mut senses),
                _ => {
                    if senses.remove(id).is_some() {
                        reading.renamed.set(true);
                    }
                }
            }
        }
        for entity in &changes.changed {
            again(entity, &mut senses);
        }
        for (entity, moved) in &changes.moved {
            if !move_only(moved, &mut senses) {
                again(entity, &mut senses);
            }
        }
        let removed = changes
            .glides
            .read()
            .chain(changes.scales.read())
            .chain(changes.rotations.read())
            .chain(changes.colors.read())
            .chain(changes.players.read())
            .chain(changes.customs.read())
            .chain(changes.bodies.0.read())
            .chain(changes.bodies.1.read());
        for entity in removed {
            again(entity, &mut senses);
        }
        // Where a child stands in its parent's frame moves with the parent.
        for child in engine.parents.keys() {
            if let Some(&entity) = engine.entities.get(child) {
                again(entity, &mut senses);
            }
        }
        for id in engine.attached.carriers("Light") {
            if let Some(sense) = senses.get_mut(id) {
                sense.casts_shadows = crate::lights::casts_shadows(engine, reading.lights, id);
            }
        }
        for id in engine.attached.carriers("Emitter") {
            if let Some(sense) = senses.get_mut(id) {
                sense.particles = reading.particles_of(id);
            }
        }
        // Someone came or went without the engine's maps hearing of it.
        full = senses.len() != everyone;
    }
    if full {
        reading.refresh_all(engine, &actors, &supported, &mut senses);
    }
    for id in changes.touching.iter() {
        if !engine.touching.contains_key(id)
            && let Some(sense) = senses.get_mut(id)
        {
            sense.touching = Default::default();
        }
    }
    for (id, touching) in &engine.touching {
        if let Some(sense) = senses.get_mut(id)
            && !Arc::ptr_eq(&sense.touching, touching)
        {
            sense.touching = touching.clone();
        }
    }
    keep_names(&mut changes.touching, engine.touching.keys());
    for id in changes.grounded.iter() {
        if !supported.contains(id.as_str())
            && let Some(sense) = senses.get_mut(id)
        {
            sense.grounded = false;
        }
    }
    for id in &supported {
        if !changes.grounded.contains(*id)
            && let Some(sense) = senses.get_mut(*id)
        {
            sense.grounded = true;
        }
    }
    keep_names(&mut changes.grounded, supported.iter().copied());
    blockloom_core::sense::publish_run_actors(senses, &engine.vm, reading.renamed.get());
}

/// Moves an actor's entry to where it stands. False when it needs the whole
/// reading: it is new, or changed size, which its collider follows.
fn move_only(
    (id, transform, pose, velocity_2d, velocity_3d): (
        &ActorId,
        &Transform,
        Option<&PhysicsPose>,
        Option<&bevy_rapier2d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::Velocity>,
    ),
    senses: &mut IdMap<ActorSense>,
) -> bool {
    let transform = pose.map_or(transform, |pose| &pose.0);
    let Some(sense) = senses.get_mut(&id.0) else {
        return false;
    };
    if sense.sized != transform.scale.to_array() {
        return false;
    }
    sense.position = transform.translation.to_array();
    // A child's place in its parent's frame is read after everyone moved.
    if sense.parent.is_empty() {
        sense.local_position = sense.position;
    }
    sense.rotation = degrees_of(transform);
    (sense.velocity, sense.angular_velocity) = motion_of(velocity_2d, velocity_3d);
    true
}

fn degrees_of(transform: &Transform) -> [f32; 3] {
    let (x, y, z) = transform.rotation.to_euler(EulerRot::XYZ);
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

/// A 2D body turns about z only; anything with no body reads zero.
fn motion_of(
    velocity_2d: Option<&bevy_rapier2d::prelude::Velocity>,
    velocity_3d: Option<&bevy_rapier3d::prelude::Velocity>,
) -> ([f32; 3], [f32; 3]) {
    match (velocity_2d, velocity_3d) {
        (Some(body), _) => (
            [body.linear.x, body.linear.y, 0.0],
            [0.0, 0.0, body.angular],
        ),
        (_, Some(body)) => (body.linear.to_array(), body.angular.to_array()),
        _ => ([0.0; 3], [0.0; 3]),
    }
}

/// Makes `held` the names in `now`, touching nothing when it already is.
fn keep_names(
    held: &mut HashSet<String>,
    now: impl ExactSizeIterator<Item = impl AsRef<str>> + Clone,
) {
    if held.len() == now.len() && now.clone().all(|id| held.contains(id.as_ref())) {
        return;
    }
    held.clear();
    held.extend(now.map(|id| id.as_ref().to_string()));
}

/// What a snapshot reads besides the engine and the actor's own entity.
struct Reading<'a> {
    mode: Mode,
    particles: Option<&'a crate::vfx::ParticleSenses>,
    lights: &'a crate::lights::LightsRun,
    /// Set once an actor came, went or changed its name.
    renamed: std::cell::Cell<bool>,
}

impl Reading<'_> {
    fn particles_of(&self, id: &str) -> blockloom_core::vfx::ParticleSense {
        self.particles
            .and_then(|particles| particles.0.get(id).copied())
            .unwrap_or_default()
    }

    fn refresh_all(
        &self,
        engine: &Engine,
        actors: &Sensed,
        supported: &HashSet<&str>,
        senses: &mut IdMap<ActorSense>,
    ) {
        let mut seen = 0usize;
        for actor in actors {
            seen += 1;
            self.refresh(engine, actors, supported, actor, senses);
        }
        // Actors that left the world since the last sample.
        if senses.len() != seen {
            let live: HashSet<&str> = actors.iter().map(|(id, ..)| id.0.as_str()).collect();
            senses.retain(|id, _| live.contains(id.as_str()));
            self.renamed.set(true);
        }
    }

    /// Reads one actor into its entry, reusing what the entry holds.
    fn refresh(
        &self,
        engine: &Engine,
        actors: &Sensed,
        supported: &HashSet<&str>,
        (
            id,
            transform,
            visibility,
            custom,
            glide,
            scale,
            rotation,
            color,
            player,
            pose,
            velocity_2d,
            velocity_3d,
            mass_2d,
            mass_3d,
        ): SensedActor<'_>,
        senses: &mut IdMap<ActorSense>,
    ) {
        let transform = if engine.running {
            pose.map(|pose| &pose.0).unwrap_or(transform)
        } else {
            transform
        };
        // The parent's world transform inverted onto this actor's own: the
        // world position itself when it hangs off nothing, or its parent is
        // gone. The inverse of `world_of`, which places an offset.
        let parent = engine.parents.get(&id.0);
        let local_position = parent
            .and_then(|parent| engine.entities.get(parent))
            .and_then(|&entity| actors.get(entity).ok())
            .map(|(_, parent, _, _, _, _, _, _, _, pose, ..)| {
                let parent = if engine.running {
                    pose.map(|pose| &pose.0).unwrap_or(parent)
                } else {
                    parent
                };
                local_of(parent, transform.translation)
            })
            .unwrap_or(transform.translation.to_array());
        // One lookup: an actor's id is a long string to hash.
        let actor = engine.actor(&id.0);
        let (layer, mask, trigger) = engine.filter_for(&id.0, actor);
        let attached = engine.attached.get(&id.0);
        let has_body = attached.is_some_and(|held| held.contains("Body"));
        let shape = match actor {
            Some(actor) if has_body => collider_shape(actor, self.mode, transform),
            _ => blockloom_core::sense::ColliderShape::None,
        };
        if !senses.contains_key(id.0.as_str()) {
            senses.insert(id.0.clone(), ActorSense::default());
            self.renamed.set(true);
        }
        let Some(sense) = senses.get_mut(id.0.as_str()) else {
            return;
        };
        let name = actor.map_or("", |actor| actor.name.as_str());
        if sense.name != name {
            sense.name = name.to_string();
            self.renamed.set(true);
        }
        sense.position = transform.translation.to_array();
        sense.local_position = local_position;
        sense.rotation = degrees_of(transform);
        sense.sized = transform.scale.to_array();
        sense.scale = size_of(
            transform,
            actor.map_or([1.0; 3], |actor| actor.placement().stretch),
        );
        sense.visible = *visibility != Visibility::Hidden;
        match parent {
            Some(parent) => sense.parent.clone_from(parent),
            None => sense.parent.clear(),
        }
        sense.is_clone = engine.clones.contains_key(&id.0);
        sense.tweening =
            glide.is_some() || scale.is_some() || rotation.is_some() || color.is_some();
        match player {
            Some(player) => {
                sense.anim_clip.clone_from(&player.clip);
                sense.anim_frame = player.frame;
                sense.anim_playing = player.playing;
            }
            None => {
                sense.anim_clip.clear();
                sense.anim_frame = 0;
                sense.anim_playing = false;
            }
        }
        match engine.last_created.get(&id.0) {
            Some(made) => sense.last_created.clone_from(made),
            None => sense.last_created.clear(),
        }
        match engine.touching.get(&id.0) {
            Some(touching) => sense.touching = touching.clone(),
            None if sense.touching.is_empty() => {}
            None => sense.touching = Default::default(),
        }
        match attached {
            Some(attached) => sense.attached = attached.clone(),
            None => sense.attached = Default::default(),
        }
        match custom {
            Some(custom) => sense.components.clone_from(&custom.0),
            None => sense.components.clear(),
        }
        sense.has_body = has_body;
        sense.trigger = trigger;
        sense.casts_shadows = crate::lights::casts_shadows(engine, self.lights, &id.0);
        sense.layer = layer;
        sense.mask = mask;
        sense.shape = shape;
        // Rapier's own motion and mass, sampled with the rest of the fixed
        // tick so blocks, compiled logic and scripts agree.
        (sense.velocity, sense.angular_velocity) = motion_of(velocity_2d, velocity_3d);
        sense.mass = mass_2d
            .map(|mass| mass.get().mass)
            .or_else(|| mass_3d.map(|mass| mass.get().mass))
            .unwrap_or(0.0);
        sense.grounded = supported.contains(id.0.as_str());
        sense.particles = self.particles_of(&id.0);
        let spec = engine.spec_of(&id.0);
        if sense.spec.as_ref().map(std::sync::Arc::as_ptr)
            != spec.as_ref().map(std::sync::Arc::as_ptr)
        {
            sense.spec = spec;
        }
    }
}

/// Publishes the snapshot reporter blocks read, and starts `when key pressed`
/// strands for keys that went down this frame.
///
/// Runs after the frame's input has landed (`type_into_focused_input`,
/// `detect_clicks`), so the snapshot reflects the click that fired a strand
/// rather than the frame before it - a one-shot `when input changed` strand
/// would otherwise read the value the click just moved away from.
pub fn publish_sensors(
    mut engine: NonSendMut<Engine>,
    manager: Res<crate::ui::UiManager>,
    time: (Res<Time>, Res<Time<Real>>),
    dimension: Res<Dimension>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    pads: Query<&Gamepad>,
    touches: Res<Touches>,
    mut motion: MessageReader<MouseMotion>,
    mut focus: MessageReader<WindowFocused>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
    actors: Sensed,
    (sound, player, cine, input_run, mut workbench, thumbs, curved): (
        Res<crate::sound::SoundState>,
        Option<Res<crate::xr::PlayerSpace>>,
        Option<Res<crate::cinematic::CinePlayer>>,
        Option<Res<InputRun>>,
        Option<ResMut<crate::workbench::WorkbenchHost>>,
        Option<Res<crate::touch_controls::TouchControls>>,
        Option<Res<crate::curved::CurvedGround>>,
    ),
    (atmosphere, water, particles, scaling, lights): (
        Option<Res<crate::atmosphere::Atmosphere>>,
        Option<Res<crate::water::WaterSample>>,
        Option<Res<crate::vfx::ParticleSenses>>,
        Option<Res<crate::quality::Scaling>>,
        Option<Res<crate::lights::LightsRun>>,
    ),
    preview_pointer: Option<ResMut<crate::preview::PreviewPointer>>,
) {
    let (time, real) = time;
    let now = time.elapsed_secs_f64();
    let mut held: HashSet<String> = keys.get_pressed().filter_map(key_name).collect();
    // The Copilot key arrives as Shift+Super+F23: answer to `copilot` too.
    if is_copilot_chord(keys.get_pressed()) {
        held.insert("copilot".to_string());
    }
    // OS-confirmed focus, not the component: `Window::focused` defaults to
    // true and winit only reports changes, so a game opened behind the
    // editor would otherwise read focused until the heat death of the run.
    for event in focus.read() {
        engine.window_focused = event.focused;
    }
    // A live preview pointer counts as attention: the OS window sits behind
    // the editor while the viewport is used, so it would otherwise never
    // report focus.
    let preview_live = preview_pointer
        .as_ref()
        .is_some_and(|pointer| crate::preview::pointer_live(pointer));
    let focused = engine.window_focused || preview_live;
    let mouse = preview_pointer
        .as_ref()
        .and_then(|pointer| {
            let pos = pointer.pos.filter(|_| preview_live)?;
            screen_to_world(dimension.0, pos, &cameras)
        })
        .or_else(|| mouse_world_position(dimension.0, &windows, &cameras))
        .map(|at| crate::curved::under(curved.as_deref(), &cameras, at))
        .unwrap_or_default();
    // The pointer travels a few pixels a frame, not a teleport: sum the
    // motion events into one delta so a reporter reads what moved since last
    // frame, whichever half of the window it crossed.
    let mut mouse_delta = [0.0f32; 2];
    for moved in motion.read() {
        mouse_delta[0] += moved.delta.x;
        mouse_delta[1] += moved.delta.y;
    }
    if let Some(mut pointer) = preview_pointer {
        mouse_delta[0] += pointer.delta.x;
        mouse_delta[1] += pointer.delta.y;
        pointer.delta = Vec2::ZERO;
    }
    // Motion events are raw device input: they arrive whichever window holds
    // the cursor, including the editor beside this one. A game that answered
    // those would turn under a cursor it can't see, so only a focused window
    // feeds its game. The drain above still runs, so nothing stale bursts
    // out the moment focus lands.
    let fenced = workbench.as_ref().is_some_and(|w| w.is_fenced());
    let menu_open = thumbs.as_ref().is_some_and(|t| t.menu_open);
    if !focused || fenced || menu_open {
        mouse_delta = [0.0; 2];
    }
    let look = blockloom_core::sense::read(|s| {
        [
            s.look[0] + f64::from(mouse_delta[0]),
            s.look[1] + f64::from(mouse_delta[1]),
        ]
    });

    let senses = if engine.running {
        blockloom_core::sense::take_actors()
    } else {
        let none = crate::lights::LightsRun::default();
        let lights = lights.as_deref().unwrap_or(&none);
        // The editable transforms, which the next run's first tick rereads.
        engine.senses_stale.set(true);
        let mut senses = blockloom_core::sense::take_actors();
        let reading = Reading {
            mode: dimension.0,
            particles: particles.as_deref(),
            lights,
            renamed: Default::default(),
        };
        let supported = engine.contacts.supported();
        reading.refresh_all(&engine, &actors, &supported, &mut senses);
        senses
    };

    // Wanted and focused reads as held: the component alone would still say
    // Locked after an unfocused request the backend silently dropped, and
    // reading the window back can't see that drop either.
    let mouse_locked = engine.wants_cursor_locked && focused && !menu_open;

    // Capture raw device holds before fencing so controls held across Create
    // transitions stay fenced on exit until neutral is observed.
    let mut raw_mouse: HashSet<String> = HashSet::new();
    if focused && buttons.pressed(MouseButton::Left) {
        raw_mouse.insert("left".to_string());
    }
    if focused && buttons.pressed(MouseButton::Right) {
        raw_mouse.insert("right".to_string());
    }
    if focused && buttons.pressed(MouseButton::Middle) {
        raw_mouse.insert("middle".to_string());
    }
    // Track raw buttons/axes across all pads because `player == 0` actions
    // merge every pad during Play; fencing against the full pool ensures a
    // button held by Player 2 while Player 1 exits Create never fires a false
    // press on Player 1's merged actions, while Player 2's own pad stays live.
    let mut raw_all_pad_buttons: HashSet<String> = HashSet::new();
    let mut raw_all_pad_axes: HashMap<String, f32> = HashMap::new();
    for pad in pads.iter() {
        for button in GamepadButton::all() {
            if pad.pressed(button) {
                raw_all_pad_buttons.insert(pad_button_name(button));
            }
        }
        for axis in GamepadAxis::all() {
            if let Some(value) = pad.get(axis) {
                let name = pad_axis_name(axis);
                let kept = raw_all_pad_axes.get(&name).copied().unwrap_or(0.0);
                if value.abs() > kept.abs() {
                    raw_all_pad_axes.insert(name, value);
                }
            }
        }
    }
    // A finger on an on-screen control is never the game's touch.
    let claimed = |id: u64| thumbs.as_ref().is_some_and(|t| t.claims(id));
    let raw_touches: HashSet<u64> = if focused {
        touches
            .iter()
            .map(|t| t.id())
            .filter(|id| !claimed(*id))
            .collect()
    } else {
        HashSet::new()
    };
    if let Some(wb) = workbench.as_deref_mut() {
        wb.record_raw_inputs(&held, &raw_mouse, &raw_all_pad_buttons, &raw_touches);
    }

    // A focused text input owns the keyboard; Create mode fences Seat 0 keys
    // and keeps controls released/held across the boundary suppressed until neutral.
    let typing = manager.focus().is_some();
    let keys_live: HashSet<String> = if typing || fenced {
        HashSet::new()
    } else if let Some(wb) = workbench.as_deref() {
        held.iter()
            .filter(|k| !wb.is_key_fenced(k))
            .cloned()
            .collect()
    } else {
        held.clone()
    };

    // Gamepads: keep legacy all-pads merge while unfenced; isolate Seat 0
    // from Player 2+ pads only while Seat 0 is fenced in Create mode.
    let action_defs = engine.project.settings.input.actions.clone();
    let isolate_seat0_pads = fenced && action_defs.iter().any(|a| a.player >= 2);
    let mut pad_buttons: HashSet<String> = HashSet::new();
    let mut pad_taps = HashSet::new();
    let mut pad_axes: HashMap<String, f32> = HashMap::new();
    let mut pad_count = 0;
    // Each pad on its own too, for actions that belong to one local player.
    let mut each_pad: Vec<(HashSet<String>, HashMap<String, f32>)> = Vec::new();
    let mut raw_each_pad: Vec<(HashSet<String>, HashMap<String, f32>)> = Vec::new();
    for (pad_index, pad) in pads.iter().enumerate() {
        pad_count += 1;
        let seat0_owns_pad = !isolate_seat0_pads || pad_index == 0;
        let mut own_buttons: HashSet<String> = HashSet::new();
        let mut raw_own_buttons: HashSet<String> = HashSet::new();
        let mut own_axes: HashMap<String, f32> = HashMap::new();
        for button in GamepadButton::all() {
            let down = pad.pressed(button);
            if down || (pad.just_pressed(button) && pad.just_released(button)) {
                let name = pad_button_name(button);
                if down {
                    raw_own_buttons.insert(name.clone());
                }
                let seat0_fenced = workbench
                    .as_deref()
                    .is_some_and(|wb| wb.is_pad0_fenced(&name));
                if seat0_owns_pad && !fenced && !seat0_fenced {
                    if down {
                        pad_buttons.insert(name.clone());
                    } else {
                        pad_taps.insert(name.clone());
                    }
                }
                // Only filter pad 0's per-player map; Player 2+ pads stay unfiltered.
                if pad_index != 0 || !seat0_fenced {
                    own_buttons.insert(name);
                }
            }
        }
        for axis in GamepadAxis::all() {
            if let Some(value) = pad.get(axis) {
                let name = pad_axis_name(axis);
                own_axes.insert(name.clone(), value);
                if seat0_owns_pad && !fenced {
                    let kept = pad_axes.get(&name).copied().unwrap_or(0.0);
                    if value.abs() > kept.abs() {
                        pad_axes.insert(name, value);
                    }
                }
            }
        }
        each_pad.push((own_buttons, own_axes.clone()));
        raw_each_pad.push((raw_own_buttons, own_axes));
    }
    // Pad buttons and sticks keep working while typing: only the keyboard
    // belongs to the text input, so a gamepad pause button still pauses.
    let mouse_buttons: HashSet<String> = if focused && !fenced {
        raw_mouse
            .iter()
            .filter(|b| !workbench.as_deref().is_some_and(|wb| wb.is_mouse_fenced(b)))
            .cloned()
            .collect()
    } else {
        HashSet::new()
    };
    let mut key_presses = Vec::new();
    if engine.running && !typing && !fenced {
        key_presses.extend(keys.get_just_pressed().filter_map(key_name).filter(|key| {
            !workbench
                .as_deref()
                .is_some_and(|wb| wb.is_key_fenced(key) || (wb.is_exposed() && key == "f6"))
        }));
        if key_presses.iter().any(|key| key == "f23") && is_copilot_chord(keys.get_pressed()) {
            key_presses.push("copilot".to_string());
        }
    }
    let mut live = LiveInput {
        keys: keys_live.clone(),
        mouse: mouse_buttons.clone(),
        pad_buttons: pad_buttons.clone(),
        axes: pad_axes.clone(),
        // Up is positive, as a stick's is.
        mouse_delta: [mouse_delta[0], -mouse_delta[1]],
    };
    // A complete tap between redraws drives its action for one frame.
    // Raw reporters still show what is down now.
    live.pad_buttons.extend(pad_taps);
    if focused && !fenced && !menu_open {
        live.keys.extend(key_presses.iter().cloned());
        for (button, name) in [
            (MouseButton::Left, "left"),
            (MouseButton::Right, "right"),
            (MouseButton::Middle, "middle"),
        ] {
            if buttons.just_pressed(button)
                && buttons.just_released(button)
                && !workbench
                    .as_deref()
                    .is_some_and(|wb| wb.is_mouse_fenced(name))
            {
                live.mouse.insert(name.to_owned());
            }
        }
    }
    // Raw unfenced input for Seat 0 so controls held across Create transitions
    // (including buttons on another pad that merge into `player == 0` in Play)
    // are detected and stay fenced on exit until neutral.
    let raw_seat0_live = LiveInput {
        keys: if typing { HashSet::new() } else { held.clone() },
        mouse: raw_mouse.clone(),
        pad_buttons: raw_all_pad_buttons,
        axes: raw_all_pad_axes,
        mouse_delta: [0.0; 2],
    };

    // Named actions, with run-scoped remaps winning over the document.
    // Pressed/released are edges against last frame's held.
    let mut actions: HashMap<String, ActionSense> = HashMap::new();
    let mut fired_actions_seat0: Vec<String> = Vec::new();
    let mut fired_actions_other: Vec<String> = Vec::new();
    for action in &action_defs {
        let bindings = input_run
            .as_ref()
            .and_then(|run| run.0.get(&action.name.to_lowercase()))
            .cloned()
            .unwrap_or_else(|| action.bindings.clone());
        let scoped = blockloom_core::input::InputAction {
            bindings,
            ..action.clone()
        };
        let is_seat0 = action.player <= 1;
        // A later player reads only their own pad; an action in a map that
        // is off reads as released.
        let own = (action.player > 0).then(|| {
            let (buttons, axes) = if is_seat0 && fenced {
                Default::default()
            } else {
                each_pad
                    .get(usize::from(action.player) - 1)
                    .cloned()
                    .unwrap_or_default()
            };
            LiveInput {
                pad_buttons: buttons,
                axes,
                ..Default::default()
            }
        });
        let raw_own = (action.player > 0).then(|| {
            let (buttons, axes) = raw_each_pad
                .get(usize::from(action.player) - 1)
                .cloned()
                .unwrap_or_default();
            LiveInput {
                pad_buttons: buttons,
                axes,
                ..Default::default()
            }
        });
        let source = own.as_ref().unwrap_or(&live);
        let raw_source = raw_own.as_ref().unwrap_or(&raw_seat0_live);
        let on = blockloom_core::input::map_enabled(&action.map);
        let lower = action.name.to_lowercase();
        let was = engine
            .prev_action_held
            .get(&lower)
            .copied()
            .unwrap_or(false);
        // A LAN guest's seat is fed in on the fixed step (`lan::apply_seat_input`).
        let (live_held, raw_value, raw_vector) = if on {
            let read = (
                source.action_held(&scoped),
                source.action_value(&scoped),
                source.action_vector(&scoped),
            );
            match thumbs.as_ref().and_then(|t| t.action(&scoped)) {
                Some(thumb) if action.player == 0 => thumb.over(read),
                _ => read,
            }
        } else {
            (false, 0.0, [0.0; 2])
        };
        let raw_held = if on {
            raw_source.action_held(&scoped)
        } else {
            false
        };
        let (held_now, pressed, released, value, vector) = if is_seat0 && fenced {
            // Suppress charged-release edge on entry into Create; fence any
            // control held during Create so exit never synthesizes a press.
            if (was || raw_held)
                && let Some(wb) = workbench.as_deref_mut()
            {
                wb.fence_action(&lower);
            }
            (false, false, false, 0.0, [0.0; 2])
        } else if is_seat0
            && workbench
                .as_deref_mut()
                .is_some_and(|wb| wb.check_action_fenced(&lower, raw_held))
        {
            // Still waiting for neutral after returning from Create.
            (false, false, false, 0.0, [0.0; 2])
        } else {
            let pressed = live_held && !was;
            let released = !live_held && was;
            (live_held, pressed, released, raw_value, raw_vector)
        };
        engine.prev_action_held.insert(lower.clone(), held_now);
        actions.insert(
            action.name.clone(),
            ActionSense {
                held: held_now,
                pressed,
                released,
                value,
                vector,
            },
        );
        if pressed {
            if is_seat0 {
                fired_actions_seat0.push(lower);
            } else {
                fired_actions_other.push(lower);
            }
        }
    }
    // Remapped-away actions leave no stale edge behind.
    let valid_actions: HashSet<String> = engine
        .project
        .settings
        .input
        .actions
        .iter()
        .map(|action| action.name.to_lowercase())
        .collect();
    engine
        .prev_action_held
        .retain(|name, _| valid_actions.contains(name));

    // Touches in world units, press order. Unfocused windows read none, the
    // same gate the pointer delta keeps.
    let mut touch_points: Vec<TouchSense> = Vec::new();
    let mut touch_started = false;
    // The world camera's live pose, so aim blocks can read the view itself
    // instead of tracking one by hand. First camera wins, the way the
    // motor's camera-relative steering reads it.
    let camera = cameras.iter().next().map(|(_, pose)| {
        let view = pose.compute_transform();
        let at = view.translation.to_array();
        let ahead = view.forward().to_array();
        blockloom_core::sense::CameraSense {
            position: at,
            forward: ahead,
        }
    });
    if focused && !fenced {
        for touch in touches.iter() {
            if claimed(touch.id())
                || workbench
                    .as_deref()
                    .is_some_and(|wb| wb.is_touch_fenced(touch.id()))
            {
                continue;
            }
            if let Some(point) = screen_to_world(dimension.0, touch.position(), &cameras) {
                let point = crate::curved::under(curved.as_deref(), &cameras, point);
                touch_points.push(TouchSense {
                    id: touch.id(),
                    position: point,
                });
            }
        }
        touch_started = touches.iter_just_pressed().any(|t| {
            !claimed(t.id())
                && !workbench
                    .as_deref()
                    .is_some_and(|wb| wb.is_touch_fenced(t.id()))
        });
    }

    let mouse_down = mouse_buttons.contains("left");
    blockloom_core::sense::publish(Sensors {
        time: if engine.running {
            blockloom_core::sense::read(|s| s.time)
        } else {
            engine.run_time(now)
        },
        // Never frozen: what a strand the interface started reads, so a
        // clock on a pause menu keeps ticking.
        wall_time: engine.wall_time(real.elapsed_secs_f64()),
        paused: engine.paused,
        keys: keys_live,
        mouse,
        mouse_delta,
        look,
        mouse_locked,
        mouse_down,
        mouse_buttons,
        actions,
        touches: touch_points,
        gamepad_connected: pad_count > 0,
        dedicated: engine.lan.is_dedicated(),
        guest_players: crate::lan::guest_players(&engine),
        guest_keys: Default::default(),
        vr_seats: Vec::new(),
        // Set once a tick by `publish_lan`, where the blocks run.
        lan_games: Vec::new(),
        lan_hosting: false,
        gamepad_axes: pad_axes,
        gamepad_buttons: pad_buttons,
        actors: senses,
        camera: camera.unwrap_or_default(),
        vr: player.map(|player| player.sense()).unwrap_or_default(),
        ui: manager.senses(),
        ui_focus: manager.focus().unwrap_or_default().to_string(),
        screens: manager.screen_states(),
        sounds: sound.playing(),
        bus_volumes: sound.bus_volumes(),
        // The last fixed tick's, not a fresh one: a frame between ticks
        // reads what the schedulers read.
        performance: scaling.map(|s| s.sample()).unwrap_or_default(),
        atmosphere: atmosphere.map(|air| air.0.clone()).unwrap_or_default(),
        water: water.map(|water| water.0.clone()).unwrap_or_default(),
        // Set on the fixed tick by `moisture::wick_2d/3d`; carried over.
        moisture: blockloom_core::sense::read(|s| s.moisture.clone()),
        // What characters know is the last fixed tick's too.
        npcs: blockloom_core::sense::update_npcs(std::mem::take),
        // Only `corridors::lay` changes them.
        corridors: blockloom_core::sense::read(|s| s.corridors.clone()),
        // `machines::step` sets them each step.
        machines: blockloom_core::sense::read(|s| s.machines.clone()),
        // `curved::finish` sets these each step.
        curved: blockloom_core::sense::read(|s| s.curved.clone()),
        // `tiles::publish_level` fills it straight after.
        level: Default::default(),
        // `light2d::sync_lighting` fills it straight after.
        light2d: Default::default(),
        // `camera2d::apply_camera` fills it straight after.
        camera2d: Default::default(),
        current_scene: engine.project.active_scene().name.clone(),
        scene_names: engine
            .project
            .scenes
            .iter()
            .map(|s| s.name.clone())
            .collect(),
        // The last fixed tick's saves and language, not fresh ones: a frame
        // between ticks reads what the schedulers read.
        current_save_slot: blockloom_core::sense::read(|s| s.current_save_slot.clone()),
        save_slots: blockloom_core::sense::read(|s| s.save_slots.clone()),
        language: blockloom_core::sense::read(|s| s.language.clone()),
        cutscene_name: cine.as_ref().map(|c| c.name.clone()).unwrap_or_default(),
        cutscene_time: cine.as_ref().map_or(0.0, |c| c.time),
        names: if engine.running {
            blockloom_core::sense::NameIndex::for_run(&engine.vm)
        } else {
            Default::default()
        },
    });

    // Player 2+ actions always fire when running & unpaused, even while
    // Seat 0 is fenced in Create mode or typing in a UI field.
    if engine.running && !engine.paused {
        for action in fired_actions_other {
            engine.fire(Event::Action(action));
        }
    }

    // No Seat 0 world event queues while typing or while Seat 0 is fenced in Create mode.
    if engine.running && !typing && !fenced {
        for key in key_presses {
            if engine.paused && key != "escape" {
                continue;
            }
            engine.fire(Event::Key(key));
        }
        if !engine.paused {
            for action in fired_actions_seat0 {
                engine.fire(Event::Action(action));
            }
            if touch_started {
                engine.fire(Event::Touched);
            }
        }
    }
}

/// Canonical sensor spelling of a pad button.
pub(crate) fn pad_button_name(button: GamepadButton) -> String {
    normalize_pad_button(match button {
        GamepadButton::South => "south",
        GamepadButton::East => "east",
        GamepadButton::North => "north",
        GamepadButton::West => "west",
        GamepadButton::C => "c",
        GamepadButton::Z => "z",
        GamepadButton::LeftTrigger => "lefttrigger",
        GamepadButton::LeftTrigger2 => "lefttrigger2",
        GamepadButton::RightTrigger => "righttrigger",
        GamepadButton::RightTrigger2 => "righttrigger2",
        GamepadButton::Select => "select",
        GamepadButton::Start => "start",
        GamepadButton::Mode => "mode",
        GamepadButton::LeftThumb => "leftthumb",
        GamepadButton::RightThumb => "rightthumb",
        GamepadButton::DPadUp => "dpadup",
        GamepadButton::DPadDown => "dpaddown",
        GamepadButton::DPadLeft => "dpadleft",
        GamepadButton::DPadRight => "dpadright",
        GamepadButton::Other(n) => return format!("other{n}"),
    })
}

/// Canonical sensor spelling of a pad axis.
pub(crate) fn pad_axis_name(axis: GamepadAxis) -> String {
    normalize_pad_axis(match axis {
        GamepadAxis::LeftStickX => "leftstickx",
        GamepadAxis::LeftStickY => "leftsticky",
        GamepadAxis::LeftZ => "leftz",
        GamepadAxis::RightStickX => "rightstickx",
        GamepadAxis::RightStickY => "rightsticky",
        GamepadAxis::RightZ => "rightz",
        GamepadAxis::Other(n) => return format!("other{n}"),
    })
}

/// Where the pointer is in world units: straight out in 2D, and where it meets
/// the ground plane in 3D (so `mouse x`/`mouse y` name a place an actor can
/// actually stand).
pub(crate) fn mouse_world_position(
    mode: Mode,
    windows: &Query<&Window, With<PrimaryWindow>>,
    cameras: &Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
) -> Option<[f32; 2]> {
    let window = windows.iter().next()?;
    let cursor = window.cursor_position()?;
    screen_to_world(mode, cursor, cameras)
}

/// The same projection for a touch point: a finger names the same place the
/// pointer would at those window coordinates.
pub(crate) fn screen_to_world(
    mode: Mode,
    screen: Vec2,
    cameras: &Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
) -> Option<[f32; 2]> {
    let (camera, camera_transform) = cameras.iter().next()?;
    match mode {
        Mode::TwoD => {
            let point = camera.viewport_to_world_2d(camera_transform, screen).ok()?;
            Some([point.x, point.y])
        }
        Mode::ThreeD => {
            let ray = camera.viewport_to_world(camera_transform, screen).ok()?;
            let distance = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Y))?;
            let point = ray.get_point(distance);
            Some([point.x, point.z])
        }
    }
}

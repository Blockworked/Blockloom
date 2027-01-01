//! Effects shared by both dimensions, glides, tweens, the camera and pose smoothing.

use super::*;
use bevy_rapier2d::prelude::{ExternalImpulse as ExternalImpulse2d, Velocity as Velocity2d};
use bevy_rapier3d::prelude::{ExternalImpulse as ExternalImpulse3d, Velocity as Velocity3d};

/// Everyone with a Brain, by their first coordinate: a mover keeps clear of
/// the ones beside it without reading the rest.
#[derive(Default)]
struct Walkers(Vec<([f32; 2], Entity)>);

impl Walkers {
    fn gather(engine: &Engine, mode: Mode, standing: impl Fn(Entity) -> Option<Vec3>) -> Self {
        let mut all: Vec<_> = engine
            .attached
            .carriers("Brain")
            .filter_map(|id| {
                let entity = *engine.entities.get(id)?;
                let at = standing(entity)?.to_array();
                Some((nav::plane_coords(mode, at), entity))
            })
            .collect();
        all.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        Self(all)
    }

    /// Where one step at `speed` units a second along the baked mesh leads,
    /// and whether it crosses a link. No route, or no mesh at all, steps
    /// straight at the target, so the actor never idles where `go to` would
    /// have moved. A blocked voxel route holds its ground, including at a cut
    /// bridge.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &self,
        engine: &Engine,
        navmesh: Option<&NavMesh>,
        mode: Mode,
        (actor, entity): (&str, Entity),
        from3: Vec3,
        target: [f32; 3],
        speed: f32,
    ) -> (Vec3, bool) {
        let from = nav::plane_coords(mode, from3.to_array());
        let to = nav::plane_coords(mode, target);
        let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
        let max_step = speed.max(0.0) / rate;
        let brain = engine.actor(actor).and_then(|a| a.components.brain());
        let layer = brain.map_or(1, |brain| brain.layer);
        // Voxel ground routes first: the baked mesh never sees it.
        let voxel = match mode {
            Mode::ThreeD => crate::plugins::voxel_walk_step(engine, actor, from3, target),
            Mode::TwoD => None,
        };
        let route = navmesh.filter(|_| voxel.is_none()).and_then(|nav| {
            let path = nav::find_route(nav.mesh.as_ref()?, from, to, &nav.settings, layer)?;
            Some((path, &nav.settings))
        });
        let (mut next, linked) = match (voxel, route) {
            (Some(spot), _) => {
                let spot = nav::plane_coords(mode, spot.to_array());
                (nav::next_step(&[spot], from, max_step), false)
            }
            (None, Some((path, settings))) => {
                nav::next_route_step(&path, from, max_step, settings, layer)
            }
            (None, None) => (nav::next_step(&[to], from, max_step), false),
        };
        if !linked
            && voxel != Some(from3)
            && let Some(radius) = brain
                .map(|brain| brain.separation)
                .filter(|radius| *radius > 0.0)
        {
            let mut away = Vec2::ZERO;
            let near = self.0.partition_point(|(at, _)| at[0] <= from[0] - radius);
            for (point, other) in &self.0[near..] {
                if point[0] >= from[0] + radius {
                    break;
                }
                if *other == entity {
                    continue;
                }
                if (point[0] - to[0]).hypot(point[1] - to[1]) < radius * 0.5 {
                    continue;
                }
                let offset = Vec2::new(from[0] - point[0], from[1] - point[1]);
                let distance = offset.length();
                if distance > 1e-4 && distance < radius {
                    away += offset / distance * (1.0 - distance / radius);
                }
            }
            let desired = Vec2::new(next[0] - from[0], next[1] - from[1]);
            let step = (desired + away * max_step).clamp_length_max(max_step);
            next = [from[0] + step.x, from[1] + step.y];
        }
        let destination = match mode {
            Mode::TwoD => Vec3::new(next[0], next[1], from3.z),
            Mode::ThreeD => Vec3::new(next[0], from3.y, next[1]),
        };
        (destination, linked)
    }
}

/// Walks every `navigate` of an actor with a CharacterController through its
/// motor, or its controller without one, so it meets walls, floors and
/// moving ground like any other step it takes.
pub(crate) fn walk_controllers(
    engine: NonSend<Engine>,
    navmesh: Option<Res<NavMesh>>,
    journeys: Res<crate::routes::Journeys>,
    access: crate::controller::ControllerAccess,
    places: Query<&Transform, With<ActorId>>,
    mut effects: ResMut<PendingEffects>,
) {
    use blockloom_core::physics::{controller, motor};
    if !engine.running || engine.paused {
        return;
    }
    let mode = access.mode();
    let standing = |entity: Entity| Some(places.get(entity).ok()?.translation);
    let mut walkers = None;
    let mut links = Vec::new();
    for effect in &effects.0 {
        let Effect::NavigateTo {
            actor,
            target,
            speed,
        } = effect
        else {
            continue;
        };
        if engine
            .actor(actor)
            .is_none_or(|a| a.components.character_controller().is_none())
        {
            continue;
        }
        let Some((&entity, from)) = engine
            .entities
            .get(actor)
            .and_then(|entity| Some((entity, standing(*entity)?)))
        else {
            continue;
        };
        let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
        if let Some((step, asked)) = journeys.step(actor) {
            use crate::routes::Step;
            let mut velocity = match step {
                Step::Hold | Step::Place(_) => Vec3::ZERO,
                Step::Walk(velocity) => velocity,
                Step::Jump(velocity) => {
                    if let Err(why) = motor::run_op(actor, "jump", [0.0; 3]) {
                        warn!("{actor} can't jump: {why}");
                    }
                    velocity
                }
                Step::Leave => continue,
            };
            // A Narrow passage has sent it to stand aside.
            if asked != Vec3::from(*target) && matches!(step, Step::Walk(_)) {
                let way = (Vec3::from(*target) - from).with_y(0.0);
                velocity = way.normalize_or_zero() * speed.min(way.length() * rate);
            }
            let velocity = velocity.to_array();
            if !motor::walk(actor, velocity) {
                access.scope(engine.contact_ticks, || {
                    controller::move_call(actor, controller::MoveMode::Simple, velocity)
                });
            }
            continue;
        }
        let (to, linked) = walkers
            .get_or_insert_with(|| Walkers::gather(&engine, mode, standing))
            .step(
                &engine,
                navmesh.as_deref(),
                mode,
                (actor, entity),
                from,
                *target,
                *speed,
            );
        if linked {
            links.push(Effect::GoTo {
                actor: actor.clone(),
                position: to.to_array(),
            });
            continue;
        }
        let step = to - from;
        let velocity = (step * rate).to_array();
        if motor::walk(actor, velocity) {
            continue;
        }
        // Looking down on a 2D world nothing falls, so both axes are its own.
        let flat = mode == Mode::TwoD && engine.project.world.gravity == [0.0; 3];
        access.scope(engine.contact_ticks, || {
            if flat {
                controller::move_call(actor, controller::MoveMode::Move, step.to_array())
            } else {
                controller::move_call(actor, controller::MoveMode::Simple, velocity)
            }
        });
    }
    effects.0.append(&mut links);
}

/// The dimension-agnostic effects: anything that's a transform, a scale or a
/// visibility change.
pub fn apply_common(
    mut commands: Commands,
    effects: Res<PendingEffects>,
    mut engine: NonSendMut<Engine>,
    dimension: Res<Dimension>,
    navmesh: Option<Res<NavMesh>>,
    mut exit: MessageWriter<AppExit>,
    mut manager: ResMut<crate::ui::UiManager>,
    mut transforms: Query<(
        &mut Transform,
        &mut Visibility,
        Option<&mut GlobalTransform>,
    )>,
    mut controllers_2d: Query<&mut bevy_rapier2d::prelude::KinematicCharacterController>,
    mut controllers_3d: Query<&mut bevy_rapier3d::prelude::KinematicCharacterController>,
    mut velocities_2d: Query<(&mut Velocity2d, Has<ExternalImpulse2d>)>,
    mut velocities_3d: Query<(&mut Velocity3d, Has<ExternalImpulse3d>)>,
) {
    if !engine.running || engine.paused {
        return;
    }
    // Where everyone stood before the step, for the two effects that ask.
    let standing = |entity: &Entity| Some(transforms.get(*entity).ok()?.0.translation);
    let (mut navigates, mut points) = (false, false);
    for effect in &effects.0 {
        navigates |= matches!(effect, Effect::NavigateTo { .. });
        points |= matches!(effect, Effect::PointTowards { .. });
    }
    let positions: EntityHashMap<Vec3> = if points {
        engine
            .entities
            .values()
            .filter_map(|entity| Some((*entity, standing(entity)?)))
            .collect()
    } else {
        default()
    };
    let walkers = if navigates {
        Walkers::gather(&engine, dimension.0, |entity| standing(&entity))
    } else {
        Walkers::default()
    };
    let mut last = LastActor::default();

    for (index, effect) in effects.0.iter().enumerate() {
        let Some(actor) = effect_actor(effect) else {
            if let Effect::Stopped = effect {
                if engine.running {
                    // Rapier already has a step queued, but stopping skips the
                    // dimension sinks. Commit explicit velocity writes before it.
                    for effect in &effects.0[..index] {
                        let Effect::SetVelocity { actor, velocity } = effect else {
                            continue;
                        };
                        let Some(&entity) = engine.entities.get(actor) else {
                            continue;
                        };
                        let linear = Vec3::from_array(*velocity);
                        match dimension.0 {
                            Mode::TwoD => {
                                if let Ok((mut current, true)) = velocities_2d.get_mut(entity) {
                                    current.linear = linear.truncate();
                                }
                            }
                            Mode::ThreeD => {
                                if let Ok((mut current, true)) = velocities_3d.get_mut(entity) {
                                    current.linear = linear;
                                }
                            }
                        }
                    }
                }
                bridge::send(&RuntimeMessage::Stopped);
                if bridge::attached() {
                    // The editor's Stop button does the same: the Game view
                    // goes back to the document, not where the run ended.
                    end_run(&mut engine, &mut manager);
                    break;
                }
                engine.running = false;
                engine.speech.clear();
                // Nothing can press Play again in a built game, so a stopped
                // world is a finished one: `stop all` is how a game quits.
                exit.write(AppExit::Success);
            }
            continue;
        };
        let Some(entity) = last.entity(&engine, actor) else {
            continue;
        };
        let Ok((mut transform, mut visibility, mut global)) = transforms.get_mut(entity) else {
            continue;
        };
        match effect {
            Effect::Move { steps, .. } => {
                // A dynamic body is moved through its velocity instead, by the
                // dimension's own system - teleporting one every frame stops
                // the solver ever resolving a contact, and it walks through
                // walls and floors. See `dim2::apply_effects`.
                if last.moved_by_physics(&engine) {
                    continue;
                }
                let forward = forward_of(&transform, dimension.0);
                transform.translation += forward * *steps;
            }
            Effect::GoTo { position, .. } => {
                engine.lan.reset_pose(&mut commands, entity);
                commands.entity(entity).insert(crate::motor::Teleported);
                let before = *transform;
                transform.translation = vec3_in(dimension.0, *position, transform.translation);
                // Controller roots have child colliders; physics reads their global pose.
                if engine
                    .actor(actor)
                    .is_some_and(|a| a.components.character_controller().is_some())
                    && let Some(global) = global.as_deref_mut()
                {
                    *global = GlobalTransform::from(
                        global.affine()
                            * before.compute_affine().inverse()
                            * transform.compute_affine(),
                    );
                }
            }
            Effect::NavigateTo { target, speed, .. } => {
                // Its controller walked it before this, through its collisions.
                if engine
                    .actor(actor)
                    .is_some_and(|a| a.components.character_controller().is_some())
                {
                    continue;
                }
                let from3 = transform.translation;
                let rate = engine.project.world.fixed_rate.clamp(1.0, 1000.0);
                let (destination, linked) = walkers.step(
                    &engine,
                    navmesh.as_deref(),
                    dimension.0,
                    (actor, entity),
                    from3,
                    *target,
                    *speed,
                );
                let mode = dimension.0;
                if linked {
                    transform.translation = destination;
                } else if last.is_character(&engine) {
                    let delta = destination - from3;
                    match mode {
                        Mode::TwoD => {
                            if let Ok(mut controller) = controllers_2d.get_mut(entity) {
                                controller.translation = Some(
                                    controller.translation.unwrap_or(Vec2::ZERO) + delta.truncate(),
                                );
                            }
                        }
                        Mode::ThreeD => {
                            if let Ok(mut controller) = controllers_3d.get_mut(entity) {
                                controller.translation =
                                    Some(controller.translation.unwrap_or(Vec3::ZERO) + delta);
                            }
                        }
                    }
                } else if last.is_dynamic(&engine) {
                    let delta = (destination - from3) * rate;
                    match mode {
                        Mode::TwoD => {
                            if let Ok((mut velocity, _)) = velocities_2d.get_mut(entity) {
                                velocity.linear = delta.truncate();
                            }
                        }
                        Mode::ThreeD => {
                            if let Ok((mut velocity, _)) = velocities_3d.get_mut(entity) {
                                velocity.linear.x = delta.x;
                                velocity.linear.z = delta.z;
                            }
                        }
                    }
                } else {
                    transform.translation = destination;
                }
            }
            Effect::ChangePosition { axis, by, .. } => {
                if last.moved_by_physics(&engine) {
                    continue;
                }
                if let Some(index) = position_axis(dimension.0, *axis) {
                    transform.translation[index] += *by;
                }
            }
            Effect::Turn { axis, degrees, .. } => {
                // A dynamic body turns in its dimension's own system, in
                // effect order with its deferred `move`. Turning here would
                // net a turn-move-turn sandwich (how strafe is spelled) back
                // to zero before the move ever sees the turn, so both strafe
                // keys would walk forward. See `dim2|3::apply_effects`.
                if last.is_dynamic(&engine) {
                    continue;
                }
                if dimension.0 == Mode::ThreeD {
                    turn_3d(&mut transform, *axis, degrees.to_radians());
                } else if rotation_axis(dimension.0, *axis).is_some() {
                    turn_2d(&mut transform, degrees.to_radians());
                }
            }
            Effect::SetRotation { axis, degrees, .. } => {
                if dimension.0 == Mode::ThreeD {
                    set_rotation_3d(&mut transform, *axis, degrees.to_radians());
                } else if let Some(index) = rotation_axis(dimension.0, *axis) {
                    let mut euler = euler_of(&transform);
                    euler[index] = degrees.to_radians();
                    transform.rotation = quat_of(euler);
                }
            }
            Effect::PointTowards { target, .. } => {
                let here = transform.translation;
                let Some(to) = target_position(&engine, &positions, target, here) else {
                    continue;
                };
                match dimension.0 {
                    Mode::TwoD => {
                        let delta = to - here;
                        let mut euler = euler_of(&transform);
                        euler[2] = delta.y.atan2(delta.x);
                        transform.rotation = quat_of(euler);
                    }
                    Mode::ThreeD => transform.look_at(to, Vec3::Y),
                }
            }
            Effect::SetScale { factor, .. } => {
                transform.scale = Vec3::from(engine.stretch_of(actor)) * *factor
            }
            Effect::SetVisible { visible, .. } => {
                *visibility = if *visible {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
            Effect::Glide {
                seconds,
                target,
                easing,
                ..
            } => {
                let to = vec3_in(dimension.0, *target, transform.translation);
                if *seconds <= 0.0 {
                    transform.translation = to;
                    commands.entity(entity).remove::<Gliding>();
                } else {
                    commands.entity(entity).insert(Gliding {
                        from: transform.translation,
                        to,
                        elapsed: 0.0,
                        duration: *seconds,
                        easing: *easing,
                    });
                }
            }
            Effect::TweenScale {
                factor,
                seconds,
                easing,
                ..
            } => {
                let to = factor.max(0.0);
                let from = size_of(&transform, engine.stretch_of(actor));
                if *seconds <= 0.0 {
                    transform.scale = Vec3::from(engine.stretch_of(actor)) * to;
                    commands.entity(entity).remove::<TweeningScale>();
                } else {
                    commands.entity(entity).insert(TweeningScale {
                        from,
                        to,
                        elapsed: 0.0,
                        duration: *seconds,
                        easing: *easing,
                    });
                }
            }
            Effect::TweenRotation {
                axis,
                degrees,
                seconds,
                easing,
                ..
            } => {
                let from = rotation_of(&transform, dimension.0, *axis);
                if *seconds <= 0.0 {
                    set_rotation_of(&mut transform, dimension.0, *axis, *degrees);
                    commands.entity(entity).remove::<TweeningRotation>();
                } else {
                    commands.entity(entity).insert(TweeningRotation {
                        axis: *axis,
                        from,
                        to: *degrees,
                        elapsed: 0.0,
                        duration: *seconds,
                        easing: *easing,
                    });
                }
            }
            Effect::TweenColor {
                color,
                seconds,
                easing,
                ..
            } => {
                let to = parse_color(color);
                if *seconds <= 0.0 {
                    commands.entity(entity).remove::<TweeningColor>();
                    // The dimensions own the tint; leave a finished tween so
                    // the stepper paints the final color once, in both.
                    commands.entity(entity).insert(TweeningColor {
                        from: Some(to),
                        to,
                        elapsed: 1.0,
                        duration: 1.0,
                        easing: *easing,
                    });
                } else {
                    // `from` fills in on the first step from whatever is
                    // showing, so a mid-tween retarget eases out of the live
                    // color rather than snapping back to the authored one.
                    commands.entity(entity).insert(TweeningColor {
                        from: None,
                        to,
                        elapsed: 0.0,
                        duration: *seconds,
                        easing: *easing,
                    });
                }
            }
            Effect::StopTweens { .. } => {
                commands.entity(entity).remove::<Gliding>();
                commands.entity(entity).remove::<TweeningScale>();
                commands.entity(entity).remove::<TweeningRotation>();
                commands.entity(entity).remove::<TweeningColor>();
            }
            // Physics, colors and speech are somebody else's job.
            _ => {}
        }
    }
}

/// Advances every glide, and drops the component when it arrives.
/// Frozen while paused or stopped, like the VM and physics.
pub fn step_glides(
    mut commands: Commands,
    time: Res<Time>,
    engine: NonSend<Engine>,
    mut gliding: Query<(Entity, &mut Transform, &mut Gliding)>,
) {
    if !engine.running || engine.paused {
        return;
    }
    for (entity, mut transform, mut glide) in &mut gliding {
        glide.elapsed += time.delta_secs();
        let linear = (glide.elapsed / glide.duration).clamp(0.0, 1.0);
        transform.translation = glide.from.lerp(glide.to, glide.easing.apply(linear));
        if linear >= 1.0 {
            commands.entity(entity).remove::<Gliding>();
        }
    }
}

/// Advances every scale, rotation and color tween. Frozen while paused or
/// stopped, like glides. Color writes land on the sprite in 2D and the PBR
/// material in 3D, the same halves `set color` writes through.
pub fn step_tweens(
    mut commands: Commands,
    time: Res<Time>,
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    mut motion: Query<(
        Entity,
        &mut Transform,
        Option<&mut TweeningScale>,
        Option<&mut TweeningRotation>,
    )>,
    mut colors: Query<(
        Entity,
        &mut TweeningColor,
        Option<&mut Sprite>,
        Option<&MeshMaterial3d<StandardMaterial>>,
    )>,
    // Color is presentation; a headless world tweens motion only.
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let dt = time.delta_secs();
    for (entity, mut transform, scale, rotation) in &mut motion {
        if let Some(mut tween) = scale {
            tween.elapsed += dt;
            let linear = (tween.elapsed / tween.duration.max(1e-6)).clamp(0.0, 1.0);
            let value = tween.from + (tween.to - tween.from) * tween.easing.apply(linear);
            let stretch = engine
                .actor_id_of(entity)
                .and_then(|id| engine.actor(id))
                .map(|actor| actor.placement().stretch)
                .unwrap_or([1.0; 3]);
            transform.scale = Vec3::from(stretch) * value.max(0.0);
            if linear >= 1.0 {
                commands.entity(entity).remove::<TweeningScale>();
            }
        }
        if let Some(mut tween) = rotation {
            tween.elapsed += dt;
            let linear = (tween.elapsed / tween.duration.max(1e-6)).clamp(0.0, 1.0);
            let value = tween.from + (tween.to - tween.from) * tween.easing.apply(linear);
            set_rotation_of(&mut transform, dimension.0, tween.axis, value);
            if linear >= 1.0 {
                commands.entity(entity).remove::<TweeningRotation>();
            }
        }
    }
    for (entity, mut tween, sprite, material) in &mut colors {
        // First step paints from whatever is showing, so a retarget eases
        // out of the live color.
        if tween.from.is_none() {
            tween.from = Some(
                sprite
                    .as_ref()
                    .map(|sprite| sprite.color)
                    .or_else(|| {
                        material.as_ref().and_then(|handle| {
                            materials.as_ref()?.get(&handle.0).map(|mat| mat.base_color)
                        })
                    })
                    .unwrap_or(Color::WHITE),
            );
        }
        tween.elapsed += dt;
        let linear = (tween.elapsed / tween.duration.max(1e-6)).clamp(0.0, 1.0);
        let eased = tween.easing.apply(linear);
        let from = tween.from.unwrap_or(Color::WHITE);
        let mixed = mix_color(from, tween.to, eased);
        if let Some(mut sprite) = sprite {
            sprite.color = mixed;
        }
        if let Some(handle) = material
            && let Some(materials) = materials.as_mut()
            && let Some(mut mat) = materials.get_mut(&handle.0)
        {
            mat.base_color = mixed;
        }
        if linear >= 1.0 {
            commands.entity(entity).remove::<TweeningColor>();
        }
    }
}

pub(crate) fn mix_color(from: Color, to: Color, t: f32) -> Color {
    let from = from.to_srgba();
    let to = to.to_srgba();
    Color::srgba(
        from.red + (to.red - from.red) * t,
        from.green + (to.green - from.green) * t,
        from.blue + (to.blue - from.blue) * t,
        from.alpha + (to.alpha - from.alpha) * t,
    )
}

/// Drives the world camera from the actor carrying a camera component.
/// Nothing attached leaves the camera where `rebuild_world` put it.
///
/// A 2D project has no depth to stand in, so all three views mean the same
/// thing there: centre on the actor, offset by the rig's x and y.
pub fn drive_camera(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    editor: Option<Res<crate::edit::SceneEditor>>,
    time: Res<Time>,
    mut wheel: MessageReader<MouseWheel>,
    // The query service reads every Transform, so the camera's write is a separate set member.
    mut sets: ParamSet<(
        crate::queries::QueryAccess,
        Query<(&mut Transform, Option<&mut Projection>), With<WorldCamera>>,
    )>,
    mut facing: ResMut<crate::player_camera::BodyFacing>,
    mut state: Local<crate::player_camera::RigState>,
    rooms: Option<ResMut<crate::doorways3::camera::RoomViews>>,
    mut rigs: Query<(&mut CameraRig, &Transform, Option<&ActorId>), Without<WorldCamera>>,
    bodies: Query<&Transform, Without<WorldCamera>>,
    following: Option<Res<crate::server::Following>>,
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
    standing: Option<Res<crate::xr::stand::Standing>>,
    planets: Option<Res<crate::planet::Planets>>,
    outlook: Option<ResMut<crate::planet::outlook::Outlook>>,
) {
    // Scroll is read every frame so none queues up behind a held-off camera.
    let scroll: f32 = wheel
        .read()
        .map(|w| match w.unit {
            MouseScrollUnit::Line => w.y,
            MouseScrollUnit::Pixel => w.y / 40.0,
        })
        .sum();
    if workbench.is_some_and(|w| w.is_fenced()) {
        return;
    }
    // The scene view flies the camera itself.
    if editor.is_some_and(|editor| crate::edit::editing(&engine, &editor)) {
        return;
    }
    // The player's own head is the camera, and it says where their body faces.
    if standing.is_some_and(|standing| standing.actor.is_some()) {
        return;
    }
    facing.1 = None;
    let Some((mut rig, rig_pose, rig_id)) = rigs.iter_mut().next() else {
        return;
    };
    let rig_id = rig_id.map_or("", |id| id.0.as_str());
    // A LAN guest's camera follows its own seat's actor, framed by the rig.
    let seat = following.as_ref().map_or(0, |f| f.seat());
    let seated = following
        .as_ref()
        .is_some_and(|f| f.remote())
        .then(|| crate::player_camera::seat_actor(&engine, seat))
        .flatten()
        .and_then(|actor| {
            let pose = bodies.get(*engine.entities.get(&actor)?).ok()?;
            Some((actor, *pose))
        });
    let (id, target) = match &seated {
        Some((actor, pose)) => (actor.as_str(), pose),
        None => (rig_id, rig_pose),
    };
    let Ok(live) = sets.p1().single_mut().map(|(t, _)| *t) else {
        return;
    };
    let camera_of = |id: &str| {
        engine
            .actor(id)
            .and_then(|actor| actor.components.player_camera().copied())
            .filter(|spec| spec.enabled)
    };
    let spec = camera_of(id).or_else(|| camera_of(rig_id));
    facing.0.clear();
    let mut next = live;
    let dt = time.delta_secs();
    let mode = dimension.0;
    match (&spec, mode) {
        (Some(spec), Mode::TwoD) => {
            crate::player_camera::follow_2d(spec, &mut state, &rig.0, target, &mut next, dt, id);
            write_camera(&mut sets.p1(), next, None);
            return;
        }
        (None, Mode::TwoD) => {
            let offset = Vec3::from(rig.0.offset);
            next.translation = Vec3::new(
                target.translation.x + offset.x,
                target.translation.y + offset.y,
                next.translation.z,
            );
            write_camera(&mut sets.p1(), next, None);
            return;
        }
        _ => {}
    }
    let live_rig = rig.0;
    let mut edited = live_rig;
    let upright = planets
        .as_deref()
        .filter(|p| p.rules())
        .and_then(|p| state.upright(id, target, p));
    if let Some(yaw) = outlook.as_deref().and_then(|o| o.yaw) {
        state.face(yaw);
    }
    let access = sets.p0();
    crate::player_camera::pose_3d(
        &engine,
        &access,
        rooms.as_deref(),
        spec.as_ref(),
        &mut state,
        &mut edited,
        target,
        id,
        scroll,
        dt,
        &mut next,
        &mut facing,
        upright,
    );
    if edited != live_rig {
        rig.0 = edited;
    }
    if let Some(mut rooms) = rooms {
        next = rooms.route_eye(target.translation, next);
    }
    if let (Some(planets), Some(mut outlook)) = (planets, outlook) {
        if outlook.to != outlook.at && !engine.paused {
            outlook.step(dt);
        }
        next = outlook.pose(&planets, next, edited.fov.to_radians());
    }
    write_camera(&mut sets.p1(), next, Some(edited.fov));
}

/// Lays the camera's pose (and its field of view, when the rig owns it) on the world camera.
pub(crate) fn write_camera(
    cameras: &mut Query<(&mut Transform, Option<&mut Projection>), With<WorldCamera>>,
    next: Transform,
    fov: Option<f32>,
) {
    let Ok((mut live, projection)) = cameras.single_mut() else {
        return;
    };
    live.set_if_neq(next);
    if let (Some(fov), Some(mut projection)) = (fov, projection)
        && let Projection::Perspective(perspective) = projection.as_mut()
    {
        perspective.fov = fov.clamp(30.0, 110.0).to_radians();
    }
}

/// Puts every actor back at the pose its last fixed step left it at, before
/// this one starts.
///
/// [`interpolate_poses`] writes a transform part-way between two steps so the
/// display is smooth, and that drawn pose is what a fixed step would
/// otherwise find in `Transform` and build on: a `move` would add to it, and
/// `apply_parenting` would read the difference as motion the parent never
/// made. Simulation starts from the settled pose; the renderer's is only for
/// the frames in between.
pub fn restore_poses(engine: NonSend<Engine>, mut posed: Query<(&mut Transform, &PhysicsPose)>) {
    if !engine.running || engine.paused {
        return;
    }
    for (mut transform, pose) in &mut posed {
        if *transform != pose.0 {
            *transform = pose.0;
        }
    }
}

/// Where an actor is drawn, `alpha` of the way through a fixed step.
pub fn blend_pose(
    mode: blockloom_core::physics::Interpolation,
    previous: &Transform,
    current: &Transform,
    alpha: f32,
) -> Transform {
    use blockloom_core::physics::Interpolation;
    // At rest there is nothing to blend, and a slerp of equal rotations can
    // still come back an ulp off.
    if previous == current || mode == Interpolation::None {
        return *current;
    }
    // Extrapolating carries the last step's motion on by the fraction shown.
    let t = if mode == Interpolation::Extrapolate {
        1.0 + alpha
    } else {
        alpha
    };
    Transform {
        translation: previous.translation.lerp(current.translation, t),
        rotation: previous.rotation.slerp(current.rotation, t),
        scale: if mode == Interpolation::Extrapolate {
            current.scale
        } else {
            previous.scale.lerp(current.scale, t)
        },
    }
}

/// Renders actors between the poses they settled at, so nothing on screen
/// marches along at the fixed step rate - whether physics wrote the pose or a
/// step's effects did. On a high-refresh display that step pattern would
/// otherwise be visible as stutter.
pub fn interpolate_poses(
    engine: NonSend<Engine>,
    fixed: Res<Time<Fixed>>,
    mut rooms: Option<ResMut<crate::doorways3::camera::RoomViews>>,
    mut posed: Query<(
        Entity,
        &mut Transform,
        &PhysicsPose,
        &PrevPose,
        Option<&crate::physics_install::PoseSmoothing>,
    )>,
) {
    // Writes only what differs: an assignment through `DerefMut` marks the
    // transform changed, and a frame of that on every actor makes Bevy
    // propagate, re-bound and re-extract the whole scene.
    use blockloom_core::physics::Interpolation;
    let alpha = fixed.overstep_fraction();
    let frozen = !engine.running || engine.paused;
    let shared_mode = rooms
        .as_deref_mut()
        .and_then(|views| views.history.sample_clock(alpha, frozen));
    let mut crossings = rooms
        .as_deref_mut()
        .and_then(|views| views.history.begin_frame().then_some(&mut views.history));
    if frozen || shared_mode == Some(Interpolation::None) {
        // Frozen: put each actor back exactly where its last step left it.
        for (entity, mut transform, current, _, _) in &mut posed {
            if let Some(history) = &mut crossings {
                let _ = history.sample(entity, Interpolation::None, current.0, 1.);
            }
            if *transform != current.0 {
                *transform = current.0;
            }
        }
        return;
    }
    for (entity, mut transform, current, previous, smoothing) in &mut posed {
        let mode =
            shared_mode.unwrap_or_else(|| smoothing.map_or(Interpolation::Interpolate, |s| s.0));
        let next = crossings
            .as_deref_mut()
            .and_then(|history| history.sample(entity, mode, current.0, alpha))
            .unwrap_or_else(|| blend_pose(mode, &previous.0, &current.0, alpha));
        if *transform != next {
            *transform = next;
        }
    }
}

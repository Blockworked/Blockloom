//! Star ferry's drawing client. Only the local runner can get ahead of a receipt.
mod art;
mod hud;
#[cfg(unix)]
mod shared;

use super::{Arena, Cell, Effect, Input, MatchView, poll};
use bevy::{camera::ScalingMode, prelude::*, window::PrimaryWindow};

const TEAM: [Color; 2] = [Color::srgb_u8(110, 209, 255), Color::srgb_u8(255, 154, 126)];

#[cfg(unix)]
pub(super) fn shared_keys(app: &mut App) -> Result<(), String> {
    use std::os::{fd::AsFd, unix::net::UnixDatagram};
    let link = std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map(UnixDatagram::from)
        .and_then(shared::SharedKeys::new)
        .map_err(|e| {
            format!("Shared keyboard unavailable ({e}): use the local two-player launcher")
        })?;
    app.insert_resource(link)
        .add_systems(Update, shared::arrange);
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn shared_keys(_: &mut App) -> Result<(), String> {
    Err("Shared keyboard requires Unix: join on separate devices".into())
}

pub(super) fn install(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb_u8(29, 30, 32)))
        .init_resource::<Controls>()
        .add_systems(Startup, open)
        .add_systems(Update, keys.before(poll))
        .add_systems(Update, (draw, hud::update, burst, fade).after(poll));
}

#[derive(Resource, Default)]
struct Controls {
    vertical: bool,
    released: bool,
    release_hint: bool,
    reduced_motion: bool,
}

impl Controls {
    fn read(&mut self, keys: &ButtonInput<KeyCode>, active: bool, pending: Input) -> Input {
        use KeyCode::*;
        let right = [KeyD, ArrowRight];
        let left = [KeyA, ArrowLeft];
        let up = [KeyW, ArrowUp];
        let down = [KeyS, ArrowDown];
        if !active || !self.released {
            self.released = active
                && !keys.any_pressed([
                    KeyW, KeyA, KeyS, KeyD, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Space,
                ]);
            self.release_hint = active && !self.released;
            return Input::default();
        }
        let held = |pair| i8::from(keys.any_pressed(pair) || keys.any_just_pressed(pair));
        let dash = pending.dash || keys.just_pressed(Space);
        let [r, l, u, d] = [right, left, up, down].map(held);
        // The game can draw several times between proposals. Poll clears the consumed sample.
        if r + l + u + d == 0 {
            return Input { dash, ..pending };
        }
        // When cornering, the second key turns even if the first one is still down.
        let dx = r - l;
        let dy = d - u;
        if keys.any_just_pressed(up) || keys.any_just_pressed(down) {
            self.vertical = true;
        } else if keys.any_just_pressed(left) || keys.any_just_pressed(right) {
            self.vertical = false;
        }
        let (dx, dy) = if dy != 0 && (self.vertical || dx == 0) {
            (0, dy)
        } else {
            (dx, 0)
        };
        Input { dx, dy, dash }
    }
}

fn keys(
    keyboard: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut controls: ResMut<Controls>,
    mut game: ResMut<MatchView>,
    #[cfg(unix)] shared: Option<ResMut<shared::SharedKeys>>,
    mut exit: MessageWriter<AppExit>,
) {
    if game.rearm {
        controls.released = false;
    }
    if window.focused && keyboard.just_pressed(KeyCode::Escape) {
        game.input = Input::default();
        exit.write(AppExit::Success);
        return;
    }
    if window.focused && keyboard.just_pressed(KeyCode::KeyM) {
        controls.reduced_motion ^= true;
    }
    let active = window.focused && game.seat.is_some() && game.confirmed.intermission == 0;
    let source = &*keyboard;
    #[cfg(unix)]
    let (source, active) = match shared {
        Some(keys) => {
            keys.into_inner()
                .sample(source, window.focused, &game, std::time::Instant::now())
        }
        None => (source, active),
    };
    game.rearm = false;
    game.input = controls.read(source, active, game.input);
}

#[derive(Resource)]
struct Grid {
    tile: f32,
    size: Vec2,
}

impl Grid {
    fn point(&self, cell: Cell) -> Vec2 {
        let offset = Vec2::new(cell.x as f32 + 0.5, cell.y as f32 + 0.5);
        (offset * self.tile - self.size * 0.5) * Vec2::new(1., -1.)
    }
}

fn sprite(handle: Handle<Image>, size: Vec2) -> Sprite {
    Sprite {
        custom_size: Some(size),
        ..Sprite::from_image(handle)
    }
}

#[derive(Component)]
enum Piece {
    Water(Cell),
    Relay {
        cell: Cell,
        pad: bool,
        faces: [Handle<Image>; 2],
    },
    Gate(usize),
    Runner(usize),
    Star,
    Pointer,
}

fn open(
    mut commands: Commands,
    game: Res<MatchView>,
    mut images: ResMut<Assets<Image>>,
    mut fonts: ResMut<Assets<Font>>,
) {
    commands.spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: 1080.,
                min_height: 780.,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));

    let rows = &game.arena.rows;
    let extent = Vec2::new(rows[0].len() as f32, rows.len() as f32);
    let tile = (1008. / extent.x).min(594. / extent.y);
    let size = extent * tile;
    commands.insert_resource(Grid { tile, size });
    commands.spawn(sprite(images.add(art::board(&game.arena)), size));

    let gate = images.add(art::gate());
    let square = Vec2::splat(tile);
    if game.arena.has_pads() {
        let pads = [false, true].map(|pressed| images.add(art::pad(pressed)));
        let barriers = [false, true].map(|open| images.add(art::barrier(open)));
        for (y, row) in rows.iter().enumerate() {
            for (x, tag) in row.bytes().enumerate() {
                let faces = match tag {
                    b'+' => &pads,
                    b'|' => &barriers,
                    _ => continue,
                };
                let cell = Cell {
                    x: x as u8,
                    y: y as u8,
                };
                if tag == b'|' && game.arena.sluice_ticks != 0 {
                    commands.spawn((
                        Piece::Water(cell),
                        Sprite::from_color(
                            Color::srgb_u8(84, 218, 254),
                            Vec2::new(tile * 0.12, tile * 0.8),
                        ),
                    ));
                }
                commands.spawn((
                    Piece::Relay {
                        cell,
                        pad: tag == b'+',
                        faces: faces.clone(),
                    },
                    sprite(faces[0].clone(), square),
                ));
            }
        }
    }
    commands.spawn((Piece::Star, sprite(images.add(art::star()), square * 0.73)));
    commands.spawn((
        Piece::Pointer,
        sprite(images.add(art::pointer()), Vec2::new(18., 12.)),
    ));
    let runners = [0, 1].map(|seat| images.add(art::runner(seat)));
    for (seat, face) in runners.iter().enumerate() {
        commands.spawn((Piece::Runner(seat), sprite(face.clone(), square * 0.86)));
        commands.spawn((Piece::Gate(seat), sprite(gate.clone(), square)));
    }
    let font = fonts.add(Font::from_bytes(
        include_bytes!("../../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf").to_vec(),
    ));
    hud::open(&mut commands, font, runners);
}

// Interpolate a short dash across an open grate only along an unobstructed row or column.
fn through_grate(arena: &Arena, from: Cell, to: Cell) -> bool {
    let dx = from.x.abs_diff(to.x);
    let dy = from.y.abs_diff(to.y);
    if (dx != 0 && dy != 0) || !(2..=3).contains(&(dx + dy)) {
        return false;
    }
    let mut grate = false;
    for step in 0..=dx + dy {
        let x = from.x.min(to.x) + step.min(dx);
        let y = from.y.min(to.y) + step.min(dy);
        match arena.rows[y as usize].as_bytes()[x as usize] {
            b'|' => grate = true,
            b'#' | b'=' | b'~' => return false,
            _ => (),
        }
    }
    grate
}

#[derive(Default)]
struct Slide {
    target: Option<Cell>,
    delta: Vec2,
    remaining: f32,
}

impl Slide {
    fn animate(&mut self, grid: &Grid, cell: Cell, snap: bool, dash: bool, dt: f32) -> Vec2 {
        let end = grid.point(cell);
        if self.target != Some(cell) {
            self.remaining = 0.;
            if let Some(from) = self.target
                && (dash || from.x.abs_diff(cell.x) + from.y.abs_diff(cell.y) == 1)
            {
                self.delta = grid.point(from) - end;
                self.remaining = 1.;
            }
            self.target = Some(cell);
        }
        self.remaining = if snap {
            0.
        } else {
            (self.remaining - dt / 0.094).max(0.)
        };
        end + self.delta * self.remaining.powi(2)
    }
}

fn draw(
    game: Res<MatchView>,
    grid: Res<Grid>,
    controls: Res<Controls>,
    time: Res<Time<Real>>,
    mut slides: Local<[Slide; 2]>,
    mut pieces: Query<(&Piece, &mut Transform, &mut Visibility, &mut Sprite)>,
) {
    let state = &game.confirmed;
    let gates = game.arena.gates(state.tick);
    let open = game.arena.open(state);
    let motion = !controls.reduced_motion;
    let mut cells = state.position;
    if let (Some(seat), Some(prediction)) = (game.seat, game.local) {
        cells[seat] = prediction;
    }
    // Overlap offsets must not pull the other runner along with a predicted step.
    let split = [0, 1].map(|i| {
        if game.seat == Some(i) {
            cells[0] == cells[1]
        } else {
            state.position[0] == state.position[1]
        }
    });
    let positions = [0, 1].map(|i| {
        let crossed = game.effects.iter().any(|effect| match *effect {
            Effect::Cross { seat, .. } => usize::from(seat) == i,
            Effect::Restart => true,
            _ => false,
        });
        let dash = open
            && slides[i]
                .target
                .is_some_and(|from| through_grate(&game.arena, from, cells[i]));
        let mut point =
            slides[i].animate(&grid, cells[i], crossed || !motion, dash, time.delta_secs());
        if split[i] {
            point.x += [-0.23, 0.23][i] * grid.tile;
        }
        point
    });
    let phase = if motion { time.elapsed_secs() } else { 0. };
    for (piece, mut pose, mut visibility, mut sprite) in &mut pieces {
        let pose_at = Transform::from_translation;
        let transform =
            match *piece {
                Piece::Water(cell) => {
                    let [source, tank] = state.sluice.unwrap().water();
                    let height = f32::from(tank) / f32::from(source + tank);
                    let offset = Vec2::new(-0.38, (height - 1.) * 0.4) * grid.tile;
                    pose_at((grid.point(cell) + offset).extend(0.75))
                        .with_scale(Vec3::new(1., height, 1.))
                }
                Piece::Relay {
                    cell,
                    pad,
                    ref faces,
                } => {
                    let active = if pad {
                        state.position.contains(&cell)
                    } else {
                        open
                    };
                    let face = &faces[usize::from(active)];
                    if sprite.image != *face {
                        sprite.image.clone_from(face);
                    }
                    pose_at(grid.point(cell).extend(0.5))
                }
                Piece::Gate(i) => pose_at(grid.point(gates[i]).extend(1.))
                    .with_rotation(Quat::from_rotation_z(phase * [1.4, -1.4][i])),
                Piece::Star => {
                    // Keep a star visible when the wrong player stands on it in co-op.
                    let point = grid.point(state.star);
                    if state.position.contains(&state.star) {
                        pose_at((point + Vec2::splat(grid.tile * 0.31)).extend(4.5))
                            .with_scale(Vec3::splat(0.5))
                    } else {
                        let height = grid.tile * 0.05 * (phase * 4.).sin();
                        pose_at((point + Vec2::Y * height).extend(2.))
                    }
                }
                Piece::Runner(i) => {
                    let pending_star = cells[i] == state.star && cells[i] != state.position[i];
                    let tint = Color::WHITE.with_alpha(if pending_star { 0.55 } else { 1. });
                    if sprite.color != tint {
                        sprite.color = tint;
                    }
                    pose_at(positions[i].extend(3. + i as f32))
                        .with_scale(Vec3::splat(if split[i] { 0.58 } else { 1. }))
                }
                Piece::Pointer => {
                    visibility.set_if_neq(if game.seat.is_some() {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    });
                    let seat = game.seat.unwrap_or(0);
                    let lift = grid.tile * if split[seat] { 0.32 } else { 0.47 } + 6.;
                    pose_at((positions[seat] + Vec2::Y * lift).extend(5.))
                }
            };
        pose.set_if_neq(transform);
    }
}

#[derive(Component)]
struct Spark {
    velocity: Vec2,
    life: f32,
}

fn burst(mut commands: Commands, game: Res<MatchView>, grid: Res<Grid>, controls: Res<Controls>) {
    if controls.reduced_motion {
        return;
    }
    let mut scatter = |cell, color: Color, count| {
        for n in 0..count {
            let dir = Vec2::from_angle(std::f32::consts::TAU * n as f32 / count as f32);
            let speed = if n % 2 == 0 { 3.5 } else { 2.3 };
            let at = grid.point(cell) + dir * grid.tile * 0.28;
            commands.spawn((
                Spark {
                    velocity: dir * grid.tile * speed,
                    life: 1.,
                },
                Sprite::from_color(color, Vec2::splat(6.)),
                Transform::from_translation(at.extend(6.)),
            ));
        }
    };
    // The transport hands over each committed cue once. Never infer a pickup from the pose.
    for effect in &game.effects {
        match *effect {
            Effect::Collect { at, .. } => scatter(at, Color::srgb_u8(255, 216, 82), 14),
            Effect::Cross { from, to, .. } => {
                let colour = Color::srgb_u8(209, 183, 255);
                scatter(from, colour, 8);
                scatter(to, colour, 8);
            }
            Effect::Dash { seat } => scatter(
                game.confirmed.position[seat as usize],
                TEAM[seat as usize],
                6,
            ),
            Effect::Win { seat } => {
                scatter(game.confirmed.position[seat as usize], Color::WHITE, 24)
            }
            Effect::Sluice { .. } | Effect::Restart => (),
        }
    }
}

fn fade(
    mut commands: Commands,
    controls: Res<Controls>,
    time: Res<Time<Real>>,
    mut sparks: Query<(Entity, &mut Spark, &mut Transform)>,
) {
    for (entity, mut spark, mut pose) in &mut sparks {
        spark.life -= time.delta_secs() / 0.35;
        if spark.life <= 0. || controls.reduced_motion {
            commands.entity(entity).despawn();
        } else {
            pose.translation += spark.velocity.extend(0.) * spark.life * time.delta_secs();
            pose.scale = Vec3::splat(spark.life);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::multiplayer::cohort::{Profile, Rules};

    fn key_app(seat: usize) -> App {
        let mut game = MatchView::new(&Rules {
            arena: Arena::default(),
            profile: Profile::Rollback,
        })
        .unwrap();
        game.seat = Some(seat);
        game.lease.term = 3;
        game.lease.generation = 9;
        let mut app = App::new();
        app.insert_resource(game)
            .init_resource::<Controls>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, keys);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app
    }

    fn sample(app: &mut App, focused: bool, held: &[KeyCode]) -> Input {
        let world = app.world_mut();
        world
            .query::<&mut Window>()
            .single_mut(world)
            .unwrap()
            .focused = focused;
        let mut keyboard = world.resource_mut::<ButtonInput<KeyCode>>();
        keyboard.reset_all();
        for &key in held {
            keyboard.press(key);
        }
        app.update();
        std::mem::take(&mut app.world_mut().resource_mut::<MatchView>().input)
    }

    #[test]
    fn ordinary_join_requires_release_after_a_baseline_even_if_already_seated() {
        use KeyCode::*;
        let mut app = key_app(1);
        sample(&mut app, true, &[]);
        assert_eq!(sample(&mut app, true, &[KeyD]).dx, 1);
        app.world_mut().resource_mut::<MatchView>().rearm = true;
        for _ in 0..2 {
            assert_eq!(sample(&mut app, true, &[KeyD, Space]), Input::default());
        }
        assert!(!app.world().resource::<MatchView>().rearm);
        sample(&mut app, true, &[]);
        let next = sample(&mut app, true, &[ArrowUp, Space]);
        assert_eq!((next.dy, next.dash), (-1, true));
    }

    #[test]
    #[cfg(unix)]
    fn only_the_other_five_buttons_and_lease_cross_the_private_socket() {
        use KeyCode::*;
        use std::os::unix::net::UnixDatagram;
        assert!(shared::SharedKeys::new(UnixDatagram::unbound().unwrap()).is_err());
        let (a, b) = UnixDatagram::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        let mut app = key_app(0);
        app.insert_resource(shared::SharedKeys::new(a).unwrap());
        let mut bytes = [0; 64];
        sample(&mut app, true, &[]);
        assert_eq!(b.recv(&mut bytes).unwrap(), 17);
        sample(&mut app, true, &[KeyD, Space, KeyM, KeyQ, ArrowLeft, Enter]);
        assert_eq!(b.recv(&mut bytes).unwrap(), 17);
        assert_eq!(&bytes[..8], &3_u64.to_le_bytes());
        assert_eq!(&bytes[8..16], &9_u64.to_le_bytes());
        assert_eq!(bytes[16], 0b10010);
        assert!(b.recv(&mut bytes).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn one_keyboard_drives_both_clients_in_either_focus_without_repeating_dash() {
        use KeyCode::*;
        let (a, b) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let (mut one, mut two) = (key_app(0), key_app(1));
        one.insert_resource(shared::SharedKeys::new(a).unwrap());
        two.insert_resource(shared::SharedKeys::new(b).unwrap());
        for _ in 0..2 {
            sample(&mut one, true, &[]);
            sample(&mut two, false, &[]);
        }
        for first in [true, false] {
            let p1 = sample(&mut one, true, &[KeyD, Space, ArrowUp, Enter, KeyQ]);
            let p2 = sample(&mut two, false, &[KeyS, Space]);
            assert_eq!((p1.dx, p1.dy, p1.dash), (1, 0, first));
            assert_eq!((p2.dx, p2.dy, p2.dash), (0, -1, first));
        }
        assert_eq!(sample(&mut one, false, &[]), Input::default());
        assert_eq!(sample(&mut two, false, &[]), Input::default());
        for _ in 0..2 {
            sample(&mut two, true, &[]);
            sample(&mut one, false, &[]);
        }
        let p2 = sample(&mut two, true, &[KeyA, ArrowRight, Space]);
        let p1 = sample(&mut one, false, &[]);
        assert_eq!((p2.dx, p2.dash), (1, false));
        assert_eq!((p1.dx, p1.dash), (-1, true));
    }

    fn scene(game: MatchView) -> App {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Font>>()
            .init_resource::<Time<Real>>()
            .init_resource::<Controls>()
            .insert_resource(game)
            .add_systems(Startup, open)
            .add_systems(Update, (draw, hud::update, burst, fade));
        app
    }

    #[test]
    fn turns_are_cardinal_and_dash_waits_for_poll_but_not_for_a_new_seat() {
        use KeyCode::*;
        let mut controls = Controls::default();
        let mut keys = ButtonInput::default();
        let idle = Input::default();
        controls.read(&keys, true, idle);
        keys.press(KeyD);
        assert_eq!(controls.read(&keys, true, idle).dx, 1);
        keys.clear();
        keys.press(ArrowUp);
        keys.press(Space);
        let pending = controls.read(&keys, true, idle);
        assert_eq!(
            pending,
            Input {
                dx: 0,
                dy: -1,
                dash: true
            }
        );
        keys.clear();
        assert!(!controls.read(&keys, true, idle).dash);
        keys.release_all();
        assert_eq!(controls.read(&keys, true, pending), pending);
        assert_eq!(controls.read(&keys, true, idle), idle);

        keys.press(ArrowLeft);
        assert_eq!(controls.read(&keys, false, pending), idle);
        assert_eq!(controls.read(&keys, true, idle), idle);
        assert!(controls.release_hint);
        keys.release_all();
        keys.clear();
        controls.read(&keys, true, idle);
        keys.press(ArrowLeft);
        assert_eq!(controls.read(&keys, true, idle).dx, -1);
        assert!(!controls.release_hint);
    }

    #[test]
    fn crossing_or_correction_snaps_instead_of_gliding_across_the_board() {
        let grid = Grid {
            tile: 48.,
            size: Vec2::new(720., 480.),
        };
        let start = Cell { x: 4, y: 2 };
        let next = Cell { x: 5, y: 2 };
        let after = Cell { x: 6, y: 2 };
        let far = Cell { x: 11, y: 8 };
        let mut slide = Slide::default();
        let mut pose = |cell, snap| slide.animate(&grid, cell, snap, false, 1. / 60.);
        assert_eq!(pose(start, false), grid.point(start));
        let mid = pose(next, false);
        assert!(grid.point(start).x < mid.x && mid.x < grid.point(next).x);
        assert_eq!(pose(after, true), grid.point(after));
        assert_eq!(pose(far, false), grid.point(far));
    }

    #[test]
    fn predicted_pickup_moves_only_the_runner_and_never_raises_a_cue() {
        let mut game = MatchView::new(&Rules {
            arena: Arena::default(),
            profile: Profile::Rollback,
        })
        .unwrap();
        let state = game.confirmed;
        game.seat = Some(0);
        game.local = Some(state.star);
        let mut app = scene(game);
        app.update();
        let world = app.world_mut();
        let grid = world.resource::<Grid>();
        let expected = [state.star, state.position[1]].map(|c| grid.point(c));
        let star = grid.point(state.star);
        let mut positions = [Vec2::NAN; 2];
        for (piece, pose) in world.query::<(&Piece, &Transform)>().iter(world) {
            if let Piece::Runner(seat) = piece {
                positions[*seat] = pose.translation.truncate();
            } else if matches!(piece, Piece::Star) {
                assert_eq!(pose.translation.truncate(), star);
            }
        }
        assert_eq!(positions, expected);
        assert_eq!(world.resource::<MatchView>().confirmed, state);
        assert_eq!(world.query::<&Spark>().iter(world).count(), 0);
        let mut game = world.resource_mut::<MatchView>();
        game.local = None;
        game.effects.push(Effect::Collect {
            seat: 1,
            at: state.star,
        });
        app.update();
        let world = app.world_mut();
        let count = world.query::<&Spark>().iter(world).count();
        assert!(count > 0);
        world.resource_mut::<MatchView>().effects.clear();
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&Spark>().iter(world).count(), count);
    }

    #[test]
    fn pressure_plates_and_both_grates_wait_for_the_confirmed_runner() {
        let mut game = MatchView::new(&Rules {
            arena: Arena::relay(),
            profile: Profile::Rollback,
        })
        .unwrap();
        let pad = Cell { x: 3, y: 5 };
        let grate = Cell { x: 11, y: 5 };
        let near = Cell { x: 12, y: 5 };
        let far = Cell { x: 9, y: 5 };
        assert!(through_grate(&game.arena, near, far));
        assert!(through_grate(&game.arena, far, near));
        assert!(!through_grate(&game.arena, near, pad));
        assert!(!through_grate(&game.arena, near, Cell { x: 10, y: 4 }));
        game.seat = Some(0);
        game.local = Some(pad);
        let mut app = scene(game);
        let check = |app: &mut App, active: bool| {
            app.update();
            let world = app.world_mut();
            let mut grates = 0;
            for (piece, sprite, pose) in world.query::<(&Piece, &Sprite, &Transform)>().iter(world)
            {
                if let Piece::Relay {
                    cell,
                    pad: plate,
                    faces,
                } = piece
                {
                    let lit = active && (!*plate || *cell == pad);
                    assert_eq!(sprite.image, faces[usize::from(lit)]);
                    assert!(pose.translation.z < 3.);
                    grates += usize::from(!*plate);
                }
            }
            assert_eq!(grates, 2);
            let text = world
                .query::<&Text2d>()
                .iter(world)
                .any(|t| t.0.starts_with("Gates open."));
            assert_eq!(text, active);
        };
        check(&mut app, false);
        let mut game = app.world_mut().resource_mut::<MatchView>();
        game.local = None;
        game.confirmed.position = [pad, near];
        check(&mut app, true);
        app.world_mut()
            .resource_mut::<MatchView>()
            .confirmed
            .position = [Cell { x: 4, y: 5 }, grate];
        check(&mut app, false);
    }
}

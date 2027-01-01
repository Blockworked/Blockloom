//! How well a picture holds together far from everything, measured with the
//! very functions a frame uses. `cargo test -p blockloom-runtime far_ --
//! --nocapture` prints the tables that docs/architecture/planets.md quotes.

use bevy::camera::{CameraProjection, PerspectiveProjection};
use bevy::math::{DMat4, DQuat, DVec3, DVec4};
use bevy::prelude::*;
use blockloom_core::planet::kernel::place::{Place, near};

const SIZE: Vec2 = Vec2::new(1920.0, 1080.0);
const OFFSETS: [f64; 7] = [1e3, 1e4, 1e5, 1e6, 1e8, 1e10, 1e12];

fn lens() -> PerspectiveProjection {
    PerspectiveProjection {
        fov: 60f32.to_radians(),
        aspect_ratio: SIZE.x / SIZE.y,
        near: 0.1,
        far: 1000.0,
        ..default()
    }
}

/// Where a point is on screen, in the single precision a shader has.
fn pixel(view: &GlobalTransform, at: Vec3) -> Vec2 {
    let clip = lens().get_clip_from_view() * view.to_matrix().inverse() * at.extend(1.0);
    (clip.truncate().truncate() / clip.w * Vec2::new(0.5, -0.5) + 0.5) * SIZE
}

/// And truly, from the way between the two.
fn truly(turn: DQuat, way: DVec3) -> Vec2 {
    let clip: DMat4 = lens().get_clip_from_view().as_dmat4();
    let p: DVec4 = clip * (turn.inverse() * way).extend(1.0);
    (Vec2::new((p.x / p.w) as f32, (p.y / p.w) as f32) * Vec2::new(0.5, -0.5) + 0.5) * SIZE
}

/// Things a walker looks at, metres from the eye.
fn things() -> Vec<DVec3> {
    let mut all = Vec::new();
    for far in [0.7, 2.0, 11.0, 90.0, 800.0] {
        for (x, y) in [(0.013, 0.009), (-0.37, 0.21), (0.44, -0.3)] {
            all.push(DVec3::new(x * far, y * far, -far));
        }
    }
    all
}

/// Views that are open at once, each its own way off and its own turn.
fn views(count: usize) -> Vec<(DVec3, DQuat)> {
    let all = [
        (DVec3::new(0.31, 1.72, 0.11), DQuat::IDENTITY),
        (DVec3::new(640.2, 90.7, -311.9), DQuat::from_rotation_y(1.1)),
        (
            DVec3::new(-2.4e5, 1.9e5, 3.3e5),
            DQuat::from_rotation_y(-2.2) * DQuat::from_rotation_x(-0.4),
        ),
        (
            DVec3::new(4.1e8, -7.7e7, 9.0e8),
            DQuat::from_rotation_x(0.9),
        ),
    ];
    all[..count].to_vec()
}

#[derive(Debug, Default, Clone, Copy)]
struct Worst {
    /// Metres between where a thing is and where it is drawn.
    place: f64,
    /// Pixels the same way.
    pixels: f32,
    /// Pixels it seems to move by while nothing does, when the eye's own
    /// origin changes from one frame to the next.
    history: f32,
    /// Metres between two things a centimetre apart.
    pair: f64,
}

/// The engine as it was: one single precision place for everything.
fn absolute(offset: f64, count: usize) -> Worst {
    let mut worst = Worst::default();
    for (at, turn) in views(count) {
        let eye = DVec3::splat(offset) + at;
        let view = GlobalTransform::from(
            Transform::from_translation(eye.as_vec3()).with_rotation(turn.as_quat()),
        );
        for way in things() {
            let way = turn * way;
            let drawn = (eye + way).as_vec3();
            note(&mut worst, &view, eye.as_vec3(), turn, way, drawn);
            let next = (eye + way + DVec3::X * 0.01).as_vec3();
            let gap = f64::from((next - drawn).length()) - 0.01;
            worst.pair = worst.pair.max(gap.abs());
        }
    }
    worst
}

/// Places counted in sectors, and one origin for each view.
fn relative(offset: f64, count: usize) -> Worst {
    let mut worst = Worst::default();
    let base = Place::from_metres(DVec3::splat(offset)).unwrap();
    for (at, turn) in views(count) {
        let eye = base.offset(at).unwrap();
        // The view's origin is a round place near it, not the eye itself,
        // so it stays for many frames.
        let origins = [DVec3::ZERO, DVec3::new(-128.0, 64.0, 128.0)].map(|shift| {
            let round = (eye.rest() / 128.0).floor() * 128.0;
            Place::new(eye.sector(), round + shift).unwrap()
        });
        for way in things() {
            let way = turn * way;
            let thing = eye.offset(way).unwrap();
            let mut seen = [Vec2::ZERO; 2];
            for (k, origin) in origins.iter().enumerate() {
                let from = |p: &Place| near(p.from(origin, 1e6).unwrap(), DVec3::ZERO);
                let (here, drawn) = (from(&eye), from(&thing));
                let view = GlobalTransform::from(
                    Transform::from_translation(here).with_rotation(turn.as_quat()),
                );
                note(&mut worst, &view, here, turn, way, drawn);
                let next = thing.offset(DVec3::X * 0.01).unwrap();
                let gap = f64::from((from(&next) - drawn).length()) - 0.01;
                worst.pair = worst.pair.max(gap.abs());
                seen[k] = pixel(&view, drawn);
            }
            worst.history = worst.history.max(seen[0].distance(seen[1]));
        }
    }
    worst
}

fn note(
    worst: &mut Worst,
    view: &GlobalTransform,
    eye: Vec3,
    turn: DQuat,
    way: DVec3,
    drawn: Vec3,
) {
    let off = ((drawn - eye).as_dvec3() - way).length();
    worst.place = worst.place.max(off);
    let miss = pixel(view, drawn).distance(truly(turn, way));
    worst.pixels = worst.pixels.max(if miss.is_finite() {
        miss
    } else {
        f32::INFINITY
    });
}

#[test]
fn far_places_are_as_sharp_as_near_ones() {
    println!(
        "| From the origin | Views | Was: off by | Was: pixels | Now: off by | Now: pixels | Now: change of origin |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for offset in OFFSETS {
        for count in [1, 2, 4] {
            let (was, now) = (absolute(offset, count), relative(offset, count));
            println!(
                "| {offset:.0e} m | {count} | {:.3} mm | {:.2} px | {:.4} mm | {:.4} px | {:.4} px |",
                was.place * 1e3,
                was.pixels,
                now.place * 1e3,
                now.pixels,
                now.history,
            );
            assert!(now.place <= 1e-3, "{offset} {count}: {now:?}");
            assert!(now.pixels <= 0.25, "{offset} {count}: {now:?}");
            assert!(now.history <= 0.25, "{offset} {count}: {now:?}");
            assert!(now.pair <= 1e-3, "{offset} {count}: {now:?}");
        }
    }
}

/// What a walker's view has today: the scene counts from its own origin in
/// single precision, and a big planet reaches far from that.
#[test]
fn far_walkers_of_one_scene_see_it_sharp() {
    println!("| From the scene's origin | Off by | Pixels at arm's length | Pixels from 2 m on |");
    println!("| --- | --- | --- | --- |");
    for off in [100.0, 1e3, 2e3, 4e3, 8e3, 16e3, 32e3, 131e3] {
        let (mut arm, mut on) = (Worst::default(), Worst::default());
        for (at, turn) in views(1) {
            let eye = DVec3::new(0.57, -0.57, 0.59) * off + at;
            let view = GlobalTransform::from(
                Transform::from_translation(eye.as_vec3()).with_rotation(turn.as_quat()),
            );
            for way in things() {
                let worst = if way.length() < 1.0 {
                    &mut arm
                } else {
                    &mut on
                };
                let way = turn * way;
                note(
                    worst,
                    &view,
                    eye.as_vec3(),
                    turn,
                    way,
                    (eye + way).as_vec3(),
                );
            }
        }
        let place = arm.place.max(on.place);
        println!(
            "| {off:.0} m | {:.3} mm | {:.3} px | {:.3} px |",
            place * 1e3,
            arm.pixels,
            on.pixels
        );
        if off <= 1e3 {
            assert!(place <= 1e-3 && arm.pixels.max(on.pixels) <= 0.25, "{off}");
        }
    }
}

#[test]
fn far_depth_tells_ground_from_what_lies_on_it() {
    // Reversed, endless and in floats, as the engine draws.
    let clip = lens().get_clip_from_view();
    let depth = |far: f32| {
        let p = clip * Vec4::new(0.0, 0.0, -far, 1.0);
        p.z / p.w
    };
    println!("| Distance | Least gap that depth tells apart |");
    println!("| --- | --- |");
    for far in [1.0f32, 10.0, 100.0, 1e3, 1e4, 1e5, 1e6, 1e7] {
        let here = depth(far);
        // The next depth further off, and how far that is.
        let next = f32::from_bits(here.to_bits() - 1);
        let gap = lens().near / next - lens().near / here;
        println!("| {far:.0e} m | {:.3} mm |", gap * 1e3);
        assert!(here > 0.0 && next > 0.0);
        assert!(gap / far < 3e-7, "{far}: {gap}");
    }
}

#[test]
fn far_picks_name_the_spot_that_was_drawn() {
    use blockloom_core::planet::kernel::Ground;
    use blockloom_core::planet::kernel::doc::Planet;
    use blockloom_core::planet::kernel::sphere::from_lat_lon;
    println!("| Eye over the ground | Worst pick |");
    println!("| --- | --- |");
    for radius in [2000.0, 8000.0] {
        let ground = Ground::new(
            Planet {
                radius,
                ..Planet::default()
            }
            .into(),
        );
        let up = from_lat_lon([31.0, 18.0]);
        let middle = -up * (radius + ground.height(up));
        for over in [1.7, 60.0, 900.0, 3.0 * radius] {
            let eye = up * over;
            let down = Transform::from_translation(eye.as_vec3())
                .looking_to(-up.as_vec3(), up.any_orthonormal_vector().as_vec3());
            let view = GlobalTransform::from(down);
            let back = view.to_matrix() * lens().get_clip_from_view().inverse();
            let mut worst = 0f32;
            for at in [[960.0, 540.0], [1100.5, 400.25], [700.0, 800.0]] {
                let at = Vec2::from(at);
                let ndc = (at / SIZE - 0.5) * Vec2::new(2.0, -2.0);
                // As `Camera::viewport_to_world` has it.
                let near = back.project_point3(ndc.extend(1.0));
                let on = back.project_point3(ndc.extend(f32::EPSILON));
                let way = (on - near).normalize();
                let from = near.as_dvec3() - middle;
                let hit = ground.cast(from, way.as_dvec3().normalize(), 1e9);
                let Some(hit) = hit else { continue };
                let drawn = (hit.at + middle).as_vec3();
                worst = worst.max(pixel(&view, drawn).distance(at));
            }
            println!("| {over:.0} m over {radius:.0} m | {worst:.4} px |");
            assert!(worst <= 0.25, "{radius} {over}: {worst}");
        }
    }
}

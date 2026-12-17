//! Study 031's decisive test, on the CPU: a dim room, an orange lamp
//! outside its doorway, and a panel that slides across the door. Probes
//! are held against a path-traced reference at three poses for error,
//! against their own converged values for ghosting, and against a closed
//! room for leaks. The thresholds are the study's: median relative error
//! at most 25%, under 15% of the old light left one second after the
//! panel stops.

use blockloom_core::bounce::{
    BounceLight, BounceSettings, BounceVolume, SkyMap, Surface, VoxelScene, reference, scene_key,
};
use glam::{Quat, Vec3};

const CELL: f32 = 0.25;
/// Fixed ticks a second, and how many ticks one full pass over the grid
/// takes: the runtime spreads a pass over a few frames.
const TICKS: usize = 30;
const TICKS_PER_PASS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pose {
    Open,
    Half,
    Closed,
}

fn surface(albedo: [f32; 3]) -> Surface {
    Surface {
        albedo,
        emission: [0.0; 3],
    }
}

fn room(pose: Pose) -> VoxelScene {
    let mut scene = VoxelScene::new(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(13.0, 6.0, 9.0), CELL);
    let grey = surface([0.6; 3]);
    let floor = surface([0.5; 3]);
    let warm = surface([0.8, 0.5, 0.3]);
    let fill = |scene: &mut VoxelScene, c: [f32; 3], h: [f32; 3], s: Surface| {
        scene.fill_box(Vec3::from(c), Quat::IDENTITY, Vec3::from(h), s)
    };
    // Floor runs out of the door; the ceiling covers the room only.
    fill(&mut scene, [6.0, -0.25, 4.0], [6.5, 0.25, 4.5], floor);
    fill(&mut scene, [4.0, 4.25, 4.0], [4.5, 0.25, 4.5], grey);
    fill(&mut scene, [-0.25, 2.0, 4.0], [0.25, 2.5, 4.5], grey);
    fill(&mut scene, [4.0, 2.0, -0.25], [4.5, 2.5, 0.25], grey);
    fill(&mut scene, [4.0, 2.0, 8.25], [4.5, 2.5, 0.25], grey);
    // The door wall at x = 8, with a 2 m wide, 3 m tall doorway.
    fill(&mut scene, [8.25, 2.0, 1.25], [0.25, 2.5, 1.75], grey);
    fill(&mut scene, [8.25, 2.0, 6.75], [0.25, 2.5, 1.75], grey);
    fill(&mut scene, [8.25, 3.75, 4.0], [0.25, 0.75, 1.0], grey);
    // A warm wall behind the lamp outside.
    fill(&mut scene, [12.25, 2.0, 4.0], [0.25, 2.5, 4.5], warm);
    // The panel slides along the inside of the door wall.
    let z = match pose {
        Pose::Open => 6.0,
        Pose::Half => 5.0,
        Pose::Closed => 4.0,
    };
    fill(&mut scene, [7.75, 1.5, z], [0.25, 1.5, 1.0], grey);
    scene
}

fn lamp() -> Vec<BounceLight> {
    vec![BounceLight::Point {
        position: Vec3::new(10.5, 1.5, 4.0),
        // About 8000 lumens of orange.
        intensity: [640.0, 320.0, 64.0],
        range: 40.0,
    }]
}

/// Points on the room's inside surfaces, with the way they face.
fn receivers() -> Vec<(&'static str, Vec3, Vec3)> {
    vec![
        ("ceiling by the door", Vec3::new(6.5, 3.99, 4.0), -Vec3::Y),
        ("ceiling middle", Vec3::new(3.0, 3.99, 4.0), -Vec3::Y),
        ("near side wall", Vec3::new(6.5, 1.5, 0.01), Vec3::Z),
        ("far side wall", Vec3::new(6.5, 1.5, 7.99), -Vec3::Z),
        ("back wall", Vec3::new(0.01, 1.5, 4.0), Vec3::X),
        (
            "floor away from the door",
            Vec3::new(2.0, 0.01, 2.0),
            Vec3::Y,
        ),
    ]
}

fn volume(bricks: [u32; 3]) -> BounceVolume {
    BounceVolume::new(
        Vec3::new(4.0, 2.0, 4.0),
        Quat::IDENTITY,
        Vec3::new(4.0, 2.0, 4.0),
        bricks,
    )
}

fn settings() -> BounceSettings {
    BounceSettings {
        rays: 128,
        hysteresis: 0.95,
        sky: SkyMap::black(),
    }
}

fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn readings(volume: &BounceVolume) -> Vec<f32> {
    receivers()
        .iter()
        .map(|(_, at, n)| luminance(volume.sample(*at, *n)))
        .collect()
}

fn truth(pose: Pose) -> Vec<f32> {
    let scene = room(pose);
    receivers()
        .iter()
        .enumerate()
        .map(|(i, (_, at, n))| {
            luminance(reference(
                &scene,
                &lamp(),
                &SkyMap::black(),
                *at,
                *n,
                4096,
                6,
                i as u64 + 1,
            ))
        })
        .collect()
}

/// Runs `ticks` fixed ticks against `scene`, each doing its share of a pass.
fn run(volume: &mut BounceVolume, scene: &VoxelScene, ticks: usize) {
    let budget = volume.len().div_ceil(TICKS_PER_PASS);
    let key = scene_key(scene, &lamp(), &settings().sky);
    for _ in 0..ticks {
        volume.notice(key);
        volume.update(scene, &lamp(), &settings(), budget);
    }
}

fn converge(volume: &mut BounceVolume, pose: Pose) {
    run(volume, &room(pose), TICKS_PER_PASS * 30);
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// How much the readings wander from pass to pass once the half open room
/// has settled: the standard deviation over the mean, worst receiver.
fn flicker(bricks: [u32; 3]) -> f32 {
    let mut probes = volume(bricks);
    converge(&mut probes, Pose::Half);
    let scene = room(Pose::Half);
    let rows: Vec<Vec<f32>> = (0..10)
        .map(|_| {
            run(&mut probes, &scene, TICKS_PER_PASS);
            readings(&probes)
        })
        .collect();
    (0..rows[0].len())
        .map(|i| {
            let mean = rows.iter().map(|r| r[i]).sum::<f32>() / rows.len() as f32;
            let var = rows.iter().map(|r| (r[i] - mean).powi(2)).sum::<f32>() / rows.len() as f32;
            var.sqrt() / mean
        })
        .fold(0.0, f32::max)
}

fn report(bricks: [u32; 3]) -> (f32, f32, f32, f32, f32) {
    let open_truth = truth(Pose::Open);
    let half_truth = truth(Pose::Half);
    let closed_truth = truth(Pose::Closed);
    let mut probes = volume(bricks);

    converge(&mut probes, Pose::Open);
    let open = readings(&probes);
    converge(&mut probes, Pose::Half);
    let half = readings(&probes);
    converge(&mut probes, Pose::Closed);
    let closed = readings(&probes);

    let mut errors = Vec::new();
    for (i, (name, ..)) in receivers().iter().enumerate() {
        let e_open = (open[i] - open_truth[i]).abs() / open_truth[i];
        let e_half = (half[i] - half_truth[i]).abs() / half_truth[i];
        println!(
            "{bricks:?} {name:>26}: open {:.4} vs {:.4} ({:>5.1}%), half {:.4} vs {:.4} ({:>5.1}%), closed {:.5} vs {:.5}",
            open[i],
            open_truth[i],
            e_open * 100.0,
            half[i],
            half_truth[i],
            e_half * 100.0,
            closed[i],
            closed_truth[i],
        );
        errors.push(e_open);
        errors.push(e_half);
    }
    let error = median(errors);

    // Leak: light left in the closed room against the open room's light.
    let leak = closed
        .iter()
        .zip(&open_truth)
        .map(|(c, o)| c / o)
        .fold(0.0f32, f32::max);

    // Ghosting: from converged open, close the panel and wait a second;
    // then from converged open, half close it and wait a second.
    let mut ghost = 0.0f32;
    for (to, settled) in [(Pose::Closed, &closed), (Pose::Half, &half)] {
        let mut probes = volume(bricks);
        converge(&mut probes, Pose::Open);
        run(&mut probes, &room(to), TICKS);
        let after = readings(&probes);
        for i in 0..after.len() {
            let delta = (open[i] - settled[i]).abs();
            if delta > open[i] * 0.05 {
                ghost = ghost.max((after[i] - settled[i]).abs() / delta);
            }
        }
    }

    // Response: how much of the change shows after three passes, on average.
    let mut probes = volume(bricks);
    converge(&mut probes, Pose::Closed);
    run(&mut probes, &room(Pose::Open), TICKS_PER_PASS * 3);
    let now = readings(&probes);
    let shown = now.iter().zip(&open).map(|(n, s)| n / s).sum::<f32>() / now.len() as f32;
    let flicker = flicker(bricks);
    let mut probes = volume(bricks);
    let scene = room(Pose::Open);
    let started = std::time::Instant::now();
    let rays = probes.update_all(&scene, &lamp(), &settings());
    println!(
        "{bricks:?}: one pass traces {rays} probe rays in {:.1} ms on this CPU",
        started.elapsed().as_secs_f64() * 1000.0
    );
    println!(
        "{bricks:?}: median error {:.1}%, leak {:.2}%, ghost after 1 s {:.1}%, shown after 3 passes {:.0}%, flicker {:.1}%",
        error * 100.0,
        leak * 100.0,
        ghost * 100.0,
        shown * 100.0,
        flicker * 100.0,
    );
    (error, leak, ghost, shown, flicker)
}

#[test]
fn the_door_lights_the_room_within_the_studys_bars() {
    let (error, leak, ghost, shown, flicker) = report([8, 4, 8]);
    assert!(error <= 0.25, "median relative error {error}");
    assert!(leak <= 0.05, "closed room leak {leak}");
    assert!(ghost <= 0.15, "ghosting {ghost}");
    assert!(shown >= 0.6, "opening the door only showed {shown}");
    assert!(flicker <= 0.1, "a still room flickers {flicker}");
}

/// The default 4x3x4 grid, two metres apart. Printed, not held to the
/// bars: `cargo test -p blockloom-core --test bounce_doorway -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn coarse_grid_numbers() {
    report([4, 3, 4]);
}

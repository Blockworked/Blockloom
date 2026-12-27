//! Timed replays use an existing pose sequence. No actor or world commands run during timing.

use super::*;
use crate::physics_debug::{Stats, metrics, register_counters};
use std::time::Instant;

type PoseFrame = [([f32; 3], f32); 5];

#[derive(Resource, Default)]
pub(super) struct Trace {
    timings: Vec<[f64; 2]>,
    poses: Vec<PoseFrame>,
}

fn elapsed(app: &App, now: Instant) -> [f64; 2] {
    let update = now.elapsed().as_secs_f64() * 1000.;
    let physics = app.world().resource::<Stats>().last_ms;
    assert!(
        physics > 0. && physics <= update,
        "physics={physics} update={update}"
    );
    [physics, update]
}

pub(super) fn measure_step(app: &mut App) {
    if !app.world().contains_resource::<Trace>() {
        step(app, 1);
        return;
    }
    let now = Instant::now();
    step(app, 1);
    let timing = elapsed(app, now);
    let frame = std::array::from_fn(|i| {
        let (pos, rot) = body_pose(app, i + 1);
        (pos.to_array(), rot.to_euler(EulerRot::YXZ).0.to_degrees())
    });
    let mut trace = app.world_mut().resource_mut::<Trace>();
    trace.timings.push(timing);
    trace.poses.push(frame);
}

fn summary(label: &str, values: &[[f64; 2]]) {
    assert!(values.len() >= 100);
    let times = [0, 1].map(|axis| {
        let mut series = values.iter().map(|row| row[axis]).collect::<Vec<_>>();
        series.sort_by(f64::total_cmp);
        [50, 95, 99].map(|p| series[(series.len() * p).div_ceil(100) - 1])
    });
    eprintln!(
        "{label} n={} ms p50 p95 p99 physics={:.4?} update={:.4?}",
        values.len(),
        times[0],
        times[1]
    );
}

fn check_counts(app: &App, expected: usize) {
    let counters = metrics(app.world().resource::<Stats>());
    let value = |id: &str| counters.iter().find(|(key, _)| *key == id).unwrap().1;
    assert_eq!(value("physics/joints"), expected as f64);
    assert!(value("physics/step_ms") > 0.);
}

fn pose_only() -> App {
    let (mut app, _) = voxel_app_with_rider(Some([5.5, 8.1, 4.5]));
    build(&mut app);
    step(&mut app, 5);
    for id in 1..=4 {
        act_scoped(&mut app, "assembly_joint_remove", json!({"id":id}));
    }
    for id in 1..=5 {
        act_scoped(
            &mut app,
            "assembly_authority",
            json!({"id":id,"authority":"kinematic"}),
        );
    }
    register_counters(&mut app);
    step(&mut app, 8);
    check_counts(&app, 0);
    app
}

fn edits(app: &mut App, label: &str) {
    let mut timings = Vec::new();
    for i in 0..144 {
        let material = if i % 2 == 0 { "stone" } else { "wood" };
        let now = Instant::now();
        act_scoped(
            app,
            "assembly_set",
            json!({"id":1,"x":0,"y":0,"z":0,"material":material}),
        );
        // Update installs the member. The following fixed step syncs the new shape.
        step(app, 2);
        timings.push(elapsed(app, now));
    }
    summary(label, &timings[16..]);
}

#[test]
#[ignore = "prints local headless timings for the walking rig and a kinematic replay"]
fn compare_fixed_costs() {
    let (mut app, player) = rig();
    register_counters(&mut app);
    drive(&mut app, &player, [0.; 4], 48);
    check_counts(&app, 4);
    app.init_resource::<Trace>();
    for _ in 0..2 {
        gait(&mut app, &player, 0.65, 3, 2).unwrap();
        gait(&mut app, &player, -0.65, 3, 2).unwrap();
    }
    let trace = app.world_mut().remove_resource::<Trace>().unwrap();
    summary("walk", &trace.timings);
    stop(&mut app, &player);
    edits(&mut app, "walk edit");
    drop(app);

    let mut replay = pose_only();
    let mut timings = Vec::new();
    for frame in trace.poses {
        for (i, ([x, y, z], yaw)) in frame.into_iter().enumerate() {
            act_scoped(
                &mut replay,
                "assembly_place",
                json!({"id":i+1,"x":x,"y":y,"z":z,"yaw":yaw}),
            );
        }
        let now = Instant::now();
        step(&mut replay, 1);
        timings.push(elapsed(&replay, now));
    }
    summary("replay", &timings);
    edits(&mut replay, "replay edit");
}

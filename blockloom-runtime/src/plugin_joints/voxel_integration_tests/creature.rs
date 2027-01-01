//! A real carved, moving grip and one dynamic item in the hosted solver.
use super::*;
use blockloom_core::creature_kit::provider::{Assemblies, Frame};

fn api(app: &mut App) -> Assemblies<impl FnMut(&str, Value) -> Result<Value, String> + '_> {
    Assemblies(move |op: &str, args: Value| {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        plugins::call_workbench_op(&mut engine, VOXEL, op, &args)
    })
}

fn frame(name: &str, side: f32) -> Frame {
    Frame {
        name: name.into(),
        bearing: [0; 3],
        point: [side, 0.25, 0.5],
        axis: [0., 0., 1.],
    }
}

fn pose(app: &mut App, id: u64) -> Vec3 {
    let list = query(app, "assemblies", &json!({}));
    let m = list["assemblies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .unwrap();
    Vec3::from_array(serde_json::from_value(m["pose"]["position"].clone()).unwrap())
}

#[test]
fn carved_grip_lifts_one_payload_and_releases_it_in_the_solver() -> Result<(), String> {
    let mut app = voxel_app();
    for x in [4, 5] {
        act(
            &mut app,
            "set",
            json!({"x":x,"y":4,"z":4,"material":"stone"}),
        );
    }
    let cell = api(&mut app).carve([4; 3], [0, 4, 0], [8, 8, 8], 0)?;
    assert_eq!(cell.count(), 256);
    for (x, label) in [(4, "grip"), (5, "payload")] {
        act(
            &mut app,
            "assemble",
            json!({"x1":x,"y1":4,"z1":4,"x2":x,"y2":4,"z2":4,"label":label}),
        );
    }
    act(
        &mut app,
        "assembly_authority",
        json!({"id":2,"authority":"dynamic"}),
    );
    let hold = {
        let mut provider = api(&mut app);
        let a = provider.bind(1, frame("end", 1.))?;
        let b = provider.bind(2, frame("loop", 0.))?;
        let hold = provider.attach("hold", &a, &b)?;
        assert!(provider.solved_tick(&hold)?.is_none());
        assert!(provider.attach("twice", &a, &b).is_err());
        hold
    };
    step(&mut app, 12);
    let first = api(&mut app).solved_tick(&hold)?.expect("solver feedback");
    let start = pose(&mut app, 2);
    act(
        &mut app,
        "assembly_motion",
        json!({"id":1,"vx":0,"vy":1,"vz":0}),
    );
    step(&mut app, 60);
    let lifted = pose(&mut app, 2);
    assert!(lifted.y - start.y > 0.6, "{start:?} to {lifted:?}");
    assert!(lifted.distance(pose(&mut app, 1) + Vec3::X) < 0.04);
    assert!(
        api(&mut app)
            .solved_tick(&hold)?
            .is_some_and(|tick| tick > first)
    );
    api(&mut app).release(&hold)?;
    assert!(api(&mut app).release(&hold).is_err());
    step(&mut app, 48);
    assert!(pose(&mut app, 2).y < lifted.y - 0.4);
    assert_eq!(
        query(&mut app, "assembly_joints", &json!({}))["joints"],
        json!([])
    );
    Ok(())
}

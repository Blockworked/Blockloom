//! A chassis slides above two interleaved runners. Only Rapier moves the five bodies.
use super::*;

mod cost;

fn fill(app: &mut App, lo: [i32; 3], hi: [i32; 3], material: &str) {
    act_scoped(
        app,
        "fill",
        json!({"x1":lo[0],"y1":lo[1],"z1":lo[2],
        "x2":hi[0],"y2":hi[1],"z2":hi[2],"material":material}),
    );
}

fn assemble(app: &mut App, lo: [i32; 3], hi: [i32; 3], label: &str) {
    act_scoped(
        app,
        "assemble",
        json!({"x1":lo[0],"y1":lo[1],"z1":lo[2],
        "x2":hi[0],"y2":hi[1],"z2":hi[2],"label":label,"authority":"dynamic"}),
    );
}

fn socket(app: &mut App, id: u64, cell: [i32; 3], face: &str, name: &str, vertical: bool) {
    act_scoped(
        app,
        "assembly_socket",
        json!({"id":id,"name":name,"face":face,
        "x":cell[0],"y":cell[1],"z":cell[2],"ax":i32::from(!vertical),"ay":i32::from(vertical),"az":0}),
    );
}

const VERTICAL: [f32; 3] = [950_000., 64_000_000., 10_000_000.];
const HORIZONTAL: [f32; 3] = [195_000., 4_000_000., 1_350_000.];

fn build(app: &mut App) {
    fill(app, [0, 0, 0], [22, 0, 8], "stone");
    fill(app, [2, 6, 3], [8, 6, 5], "wood");
    assemble(app, [2, 6, 3], [8, 6, 5], "chassis");
    socket(app, 1, [1, 0, 1], "bottom", "travel_a", false);
    socket(app, 1, [5, 0, 1], "bottom", "travel_b", false);
    for (i, x, z, h, v) in [
        (0, 3, 0, "travel_a", "rise_a"),
        (1, 7, 2, "travel_b", "rise_b"),
    ] {
        let mount = 2 + 2 * i;
        fill(app, [x - 1, 4, 3], [x + 1, 5, 5], "stone");
        assemble(app, [x - 1, 4, 3], [x + 1, 5, 5], h);
        for side in [z, z + 6] {
            fill(app, [0, 1, side], [10, 1, side], "wood");
            fill(app, [x, 2, side], [x, 2, side], "stone");
        }
        fill(app, [x, 3, z], [x, 3, z + 6], "stone");
        assemble(app, [0, 1, z], [10, 3, z + 6], v);
        socket(app, mount, [1, 1, 1], "top", h, false);
        socket(app, mount, [1, 0, 1], "bottom", v, true);
        socket(app, mount + 1, [x, 2, 4 - z], "top", v, true);
        let reach = if i == 0 { 0.9 } else { 0.025 };
        for (a, b, name, min, max, id) in [
            (mount, 1, h, -reach, reach, mount - 1),
            (mount + 1, mount, v, -0.25, 0.7, mount),
        ] {
            act_scoped(
                app,
                "assembly_join",
                json!({"a":a,"socket_a":name,"b":b,"socket_b":name,
                "name":name,"kind":"slider","min":min,"max":max}),
            );
            let [force, spring, damping] = if name == v { VERTICAL } else { HORIZONTAL };
            act_scoped(
                app,
                "assembly_joint_motor",
                json!({"id":id,"mode":"off","max_force":force,"stiffness":spring,"damping":damping}),
            );
        }
    }
    act_scoped(
        app,
        "assembly_seat",
        json!({"id":1,"name":"driver","x":3,"y":0,"z":1,
        "joint":1,"links":["rise_a","travel_b","rise_b"],"ez":3.2,"ey":0.25}),
    );
}

fn measure(app: &mut App, name: &str) -> Value {
    let state = query(app, "assembly_joint_state", &json!({"name":name,"end":"a"}));
    state["value"].clone()
}

fn chassis(app: &mut App) -> [f64; 3] {
    let all = query(app, "assemblies", &json!({}));
    serde_json::from_value(all["assemblies"][0]["position"].clone()).unwrap()
}

fn rig() -> (App, String) {
    let (mut app, player) = voxel_app_with_rider(Some([5.5, 8.1, 4.5]));
    let player = player.unwrap();
    build(&mut app);
    step(&mut app, 4);
    let state = mount_driver(&mut app, &player);
    assert_eq!(state["seated"], true, "{state}");
    (app, player)
}

fn drive(app: &mut App, player: &str, targets: [f32; 4], ticks: usize) {
    for n in 0..ticks {
        if n % 4 == 0 {
            act_scoped(
                app,
                "assembly_pilot_input",
                json!({"actor":player,"targets":targets}),
            );
        }
        cost::measure_step(app);
    }
}

fn feedback(app: &mut App) -> [Value; 4] {
    ["travel_a", "rise_a", "travel_b", "rise_b"].map(|name| measure(app, name))
}

fn loaded(foot: &Value) -> bool {
    foot["ready"] == true
        && foot["ny"].as_f64().unwrap() > 0.8
        && foot["impulse"].as_f64().unwrap() > 0.
        && foot["support"] != ""
}

fn progress(foot: &Value) -> f64 {
    foot["position"].as_f64().unwrap()
}

fn phase(step: usize, stride: f32) -> [f32; 4] {
    match step {
        0 | 6 => [0.; 4],
        1 => [0., 0.285, 0., 0.],
        2 => [stride, 0.285, 0., 0.],
        3 => [stride, 0., 0., 0.],
        4 => [stride, 0., 0., 0.285],
        5 => [0., 0., 0., 0.285],
        _ => unreachable!(),
    }
}

fn ready_to_change(step: usize, states: &[Value; 4], stride: f32) -> bool {
    let [travel, a, fixed, b] = states;
    let lifted = |foot: &Value| progress(foot) > 0.18 && foot["support"] == "";
    let near =
        |target: f32| (f64::from(target) - (progress(travel) - progress(fixed))).abs() < 0.075;
    match step {
        0 => loaded(a) && loaded(b),
        1 => lifted(a),
        2 => lifted(a) && near(stride),
        3 => loaded(a),
        4 => lifted(b),
        5 => lifted(b) && near(0.),
        6 => loaded(b),
        _ => unreachable!(),
    }
}

fn stop(app: &mut App, player: &str) {
    act_scoped(
        app,
        "assembly_pilot_input",
        json!({"actor":player,"mode":"off"}),
    );
    step(app, 1);
}

fn gait(
    app: &mut App,
    player: &str,
    stride: f32,
    cycles: u32,
    period: usize,
) -> Result<(), String> {
    let mut plant = Value::Null;
    let mut margin = f32::INFINITY;
    for _ in 0..cycles {
        for i in 0..7 {
            let mut contacts = 0;
            for n in 1..=51 {
                let states = feedback(app);
                let pos = states.each_ref().map(progress);
                let planted = states.each_ref().map(loaded);
                let slipping = i == 2 && n >= 7 && (pos[0] - pos[2]).abs() < 0.028;
                if n > 50 || slipping {
                    let status = query(app, "pilot_status", &json!({}));
                    stop(app, player);
                    return Err(format!(
                        "blocked {i}/{n} pos={pos:.3?} {planted:?} {}",
                        status["reason"]
                    ));
                }
                if i != 0 {
                    let contact = &states[if i <= 3 { 3 } else { 1 }];
                    margin = margin.min(stance_margin(app, if i <= 3 { 5 } else { 3 }));
                    if !loaded(contact) || contact["support"] != plant["support"] {
                        stop(app, player);
                        return Err(format!("lost contact {i}/{n} {pos:.3?} {planted:?}"));
                    }
                }
                let ready = ready_to_change(i, &states, stride);
                contacts = if ready { contacts + 1 } else { 0 };
                let required = if matches!(i, 0 | 3 | 6) { 3 } else { 1 };
                let change = n >= 6 && contacts >= required;
                drive(app, player, phase(i, stride), period);
                if change {
                    if matches!(i, 0 | 3 | 6) {
                        plant = states[if i == 3 { 1 } else { 3 }].clone();
                    }
                    break;
                }
            }
        }
    }
    assert!(margin > 1.0, "unstable support margin {margin}");
    eprintln!(
        "stride {stride}, period {period}, cycles {cycles}, margin {margin:.3}, chassis {:.3?}",
        chassis(app)
    );
    Ok(())
}

// Project the system's centre of mass into the stance foot's 11 by 7 footprint.
fn stance_margin(app: &App, id: usize) -> f32 {
    let world = app.world();
    let members = &world.resource::<PluginMeshes>().members;
    let body = |index| members[&(VOXEL.to_string(), format!("assembly/{index}"))].entity;
    let mut moment = Vec3::ZERO;
    let mut mass = 0.;
    for index in 1..=5 {
        let entity = body(index);
        let rp::ColliderMassProperties::MassProperties(props) =
            world.get::<rp::ColliderMassProperties>(entity).unwrap()
        else {
            panic!("a solid assembly needs explicit mass and local centre");
        };
        let pose = world.get::<Transform>(entity).unwrap();
        moment += pose.transform_point(props.local_center_of_mass) * props.mass;
        mass += props.mass;
    }
    assert!((mass - 119000.).abs() < 1., "mass {mass}");
    let stance = world.get::<Transform>(body(id)).unwrap();
    let local = stance.rotation.inverse() * (moment / mass - stance.translation);
    (5.5 - local.x.abs()).min(3.5 - local.z.abs())
}

#[test]
fn joints_use_the_last_socket_and_cell_revisions_before_first_sync() {
    let (mut app, _) = voxel_app_with_rider(None);
    build(&mut app);
    socket(&mut app, 1, [0, 0, 0], "top", "spare", false);
    act_scoped(
        &mut app,
        "assembly_set",
        json!({"id":1,"x":0,"y":0,"z":2,"material":"stone"}),
    );
    socket(&mut app, 2, [0, 0, 0], "bottom", "spare", true);
    step(&mut app, 6);
    for state in feedback(&mut app) {
        assert_eq!(state["ready"], true, "{state}");
    }
}

#[test]
fn stance_and_swing_follow_actual_contact() {
    for period in [2, 3, 4] {
        let (mut app, player) = rig();
        gait(&mut app, &player, 0.65, 3, period).unwrap();
        let forward = chassis(&mut app);
        assert!(forward[0] > 6.7, "{forward:?}");
        gait(&mut app, &player, -0.65, 2, period).unwrap();
        let back = chassis(&mut app);
        assert!(back[0] < forward[0] - 0.7, "{forward:?} -> {back:?}");
    }
}

#[test]
fn wall_stalls_the_swing_and_clearing_it_permits_a_fresh_step() {
    let (mut app, player) = rig();
    for z in [0, 6] {
        fill(&mut app, [11, 1, z], [11, 2, z], "glow");
    }
    step(&mut app, 4);
    let blocked = gait(&mut app, &player, 0.65, 1, 2).unwrap_err();
    assert!(blocked.contains("blocked 2/"), "{blocked}");
    let (foot, rot) = body_pose(&mut app, 3);
    for z in [-3.5, 3.5] {
        let toe = foot + rot * Vec3::new(5.5, 0., z);
        assert!(toe.x <= 11.02, "toe passed the stop: {toe:?}");
    }
    assert!((chassis(&mut app)[0] - 5.5).abs() < 0.1);
    coasting(&mut app, 4);
    step(&mut app, 300);
    assert!((chassis(&mut app)[0] - 5.5).abs() < 0.1);
    coasting(&mut app, 4);
    for z in [0, 6] {
        fill(&mut app, [11, 1, z], [11, 2, z], "air");
    }
    step(&mut app, 4);
    gait(&mut app, &player, 0.65, 1, 2).unwrap();
    assert!(chassis(&mut app)[0] > 5.95);
}

fn coasting(app: &mut App, remaining: usize) {
    let state = query(app, "assembly_joints", &json!({}));
    let joints = state["joints"].as_array().unwrap();
    assert_eq!(joints.len(), remaining);
    for joint in joints {
        assert_eq!(joint["motor"]["mode"], "off", "{joint}");
        assert_eq!(joint["motor"]["target"], 0.);
    }
}

#[test]
fn splitting_a_remote_foot_parks_all_surviving_drives() {
    let (mut app, player) = rig();
    drive(&mut app, &player, [0.; 4], 32);
    drive(&mut app, &player, phase(1, 0.65), 16);
    assert!(!player_controller_enabled(&player));
    assert!(loaded(&measure(&mut app, "rise_b")));
    act_scoped(
        &mut app,
        "assembly_split",
        json!({"id":5,"axis":"x","at":5,"label":"toe"}),
    );
    step(&mut app, 3);
    coasting(&mut app, 3);
    assert!(player_controller_enabled(&player));
    assert_eq!(measure(&mut app, "rise_b")["ready"], false);
    assert!(
        try_act_scoped(
            &mut app,
            "assembly_pilot_input",
            json!({"actor":player,"targets":[0,0,0,0]})
        )
        .is_err()
    );
    let state = query(&mut app, "world.save", &json!({}));
    assert_eq!(state["state"]["assemblies"][0]["seats"][0]["joint"], 0);
    act(&mut app, "world.restore", state);
    step(&mut app, 3);
    coasting(&mut app, 3);
}

#[test]
fn cutting_the_floor_invalidates_the_stance_before_the_next_solve() {
    let (mut app, player) = rig();
    drive(&mut app, &player, [0.; 4], 32);
    drive(&mut app, &player, phase(1, 0.65), 36);
    let planted = measure(&mut app, "rise_b");
    assert!(loaded(&planted), "{planted}");
    assert_eq!(planted["body"], "chunk/0/0/0");
    let before = chassis(&mut app);
    fill(&mut app, [0, 0, 0], [22, 0, 8], "air");
    let after = measure(&mut app, "rise_b");
    assert_eq!(after["support"], "", "{after}");
    stop(&mut app, &player);
    step(&mut app, 32);
    coasting(&mut app, 4);
    let fell = chassis(&mut app);
    assert!(
        fell[1] < before[1] - 1. && (fell[0] - before[0]).abs() < 0.4,
        "{before:?} -> {fell:?}"
    );
}

fn body_pose(app: &mut App, id: usize) -> (Vec3, Quat) {
    let members = query(app, "assemblies", &json!({}));
    let member = &members["assemblies"][id - 1];
    let pos: [f32; 3] = serde_json::from_value(member["position"].clone()).unwrap();
    let rot: [f32; 4] = serde_json::from_value(member["rotation"].clone()).unwrap();
    (Vec3::from_array(pos), Quat::from_array(rot))
}

fn witness(reading: &Value, local: bool) -> Vec3 {
    let axes = if local {
        ["local_x", "local_y", "local_z"]
    } else {
        ["x", "y", "z"]
    };
    Vec3::from_array(axes.map(|key| reading[key].as_f64().unwrap() as f32))
}

fn platform(first_only: bool) -> (App, String) {
    let (mut app, player) = voxel_app_with_rider(Some([5.5, 8.1, 4.5]));
    let player = player.unwrap();
    build(&mut app);
    if first_only {
        fill(&mut app, [0, 0, 1], [22, 0, 5], "air");
    }
    act_scoped(
        &mut app,
        "assemble",
        json!({"x1":0,"y1":0,"z1":0,"x2":22,"y2":0,
        "z2":if first_only {6} else {8},"label":"platform","authority":"kinematic"}),
    );
    if first_only {
        fill(&mut app, [0, 0, 1], [22, 0, 5], "stone");
    }
    step(&mut app, 5);
    assert_eq!(mount_driver(&mut app, &player)["seated"], true);
    drive(&mut app, &player, [0.; 4], 45);
    (app, player)
}

#[test]
fn a_stance_point_follows_a_turning_translated_platform_and_expires_on_edit() {
    let (mut app, player) = platform(false);
    let anchor = measure(&mut app, "rise_a");
    assert!(loaded(&anchor), "{anchor}");
    assert_eq!(anchor["body"], "assembly/6");
    let local = witness(&anchor, true);
    assert!((local.y - 1.).abs() < 0.01, "{local:?}");
    let before = witness(&anchor, false);
    act_scoped(
        &mut app,
        "assembly_motion",
        json!({"id":6,"vx":0.28,"vy":0,"vz":0.02,"turn":3}),
    );
    drive(&mut app, &player, [0.; 4], 54);
    let hit = measure(&mut app, "rise_a");
    let (center, rot) = body_pose(&mut app, 6);
    let point = center + rot * local;
    assert!(point.distance(before) > 0.15, "{point:?} {before:?}");
    assert_eq!(hit["support"], anchor["support"], "{hit}");
    assert!(
        (center + rot * witness(&hit, true)).distance(witness(&hit, false)) < 0.03,
        "{hit}"
    );
    act_scoped(
        &mut app,
        "assembly_set",
        json!({"id":6,"x":22,"y":0,"z":8,"material":"air"}),
    );
    assert_eq!(measure(&mut app, "rise_a")["support"], "");
    drive(&mut app, &player, [0.; 4], 18);
    let edited = measure(&mut app, "rise_a");
    assert!(loaded(&edited), "{edited}");
    assert_ne!(edited["support"], anchor["support"]);
}

#[test]
fn the_leading_foot_lands_on_a_shallow_step() {
    let (mut app, player) = platform(true);
    drive(&mut app, &player, phase(1, 0.65), 36);
    assert!(!loaded(&measure(&mut app, "rise_a")));
    act_scoped(
        &mut app,
        "assembly_place",
        json!({"id":6,"x":11.5,"y":0.125,"z":3.5,"yaw":0}),
    );
    drive(&mut app, &player, phase(2, 0.65), 45);
    assert!(loaded(&measure(&mut app, "rise_b")));
    drive(&mut app, &player, [0.65, 0.125, 0., 0.], 35);
    let foot = measure(&mut app, "rise_a");
    assert!(stance_margin(&app, 3) > 1.);
    assert!(loaded(&foot), "{foot}");
    assert_eq!(foot["body"], "assembly/6");
    assert!((witness(&foot, false).y - 1.125).abs() < 0.02, "{foot}");
    drive(&mut app, &player, [0.65, 0.125, 0., 0.285], 35);
    assert!(loaded(&measure(&mut app, "rise_a")));
    assert!(!loaded(&measure(&mut app, "rise_b")));
    drive(&mut app, &player, [0., 0.125, 0., 0.285], 45);
    let position = chassis(&mut app);
    assert!(position[0] > 5.85, "{position:?}");
}

#[test]
fn a_parked_machine_can_start_again_after_an_interrupted_swing() {
    for interrupted in 1..=6 {
        let (mut app, player) = rig();
        for i in 0..interrupted {
            drive(&mut app, &player, phase(i, 0.65), 40);
        }
        drive(&mut app, &player, phase(interrupted, 0.65), 14);
        stop(&mut app, &player);
        step(&mut app, 75);
        coasting(&mut app, 4);
        let parked = chassis(&mut app);
        gait(&mut app, &player, 0.65, 2, 2)
            .unwrap_or_else(|e| panic!("after phase {interrupted}: {e}"));
        let resumed = chassis(&mut app);
        assert!(
            resumed[0] > parked[0] + 0.55,
            "phase {interrupted} {parked:?} {resumed:?}"
        );
    }
}

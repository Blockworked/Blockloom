//! Grouped seats share one lease. Reject the entire command before moving any axis.
use super::*;

fn block(world: &mut WorldPlugins, name: &str, values: Value) -> Vec<Outcome> {
    let events = world.run_block(ID, name, values.as_array().unwrap(), "player");
    assert!(
        !events.iter().any(|e| matches!(e, Outcome::Error { .. })),
        "{name} {events:?}"
    );
    events
}

fn live(world: &mut WorldPlugins) -> Value {
    world.query(ID, "assembly_joints", &json!({})).unwrap()["joints"].clone()
}

fn stopped(world: &mut WorldPlugins) {
    let joints = live(world);
    assert_eq!(joints.as_array().unwrap().len(), 2);
    for joint in joints.as_array().unwrap() {
        assert_eq!(joint["motor"]["mode"], "off", "{joint}");
    }
}

fn exercise(module: CodeModule, epoch: &AtomicU64) -> Value {
    epoch.store(1, Ordering::Relaxed);
    let mut w = hosted(module);
    w.start(&resources(json!({"preset":"empty","size":[16,16,16],
        "ticks":false,"lighting":false,"edits":["fill 4 2 3 6 2 3 stone"]})));
    for (x, label) in [(4, "frame"), (5, "slide"), (6, "end")] {
        block(
            &mut w,
            "assemble_voxels",
            json!([x, 2, 3, x, 2, 3, label, "dynamic"]),
        );
    }
    for (id, name, face) in [
        (1, "push", "east"),
        (2, "push", "west"),
        (2, "pull", "east"),
        (3, "pull", "west"),
    ] {
        block(
            &mut w,
            "voxel_face_socket",
            json!([id, name, face, 0, 0, 0, 1, 0, 0]),
        );
    }
    for (id, name) in [(1, "push"), (2, "pull")] {
        block(
            &mut w,
            "join_voxel_assembly",
            json!([id + 1, name, id, name, name, "slider", -0.9, 0.9]),
        );
    }
    let sample = w
        .read(
            ID,
            "voxel_joint_state",
            &[json!("push"), json!("a")],
            "player",
        )
        .unwrap();
    assert_eq!(sample["ready"], false, "{sample}");
    assert_eq!(sample["support"], "");
    let mount = json!({"id":1,"seat":"driver","actor":"player"});
    let mut seat = json!({"id":1,"name":"driver","x":0,"y":0,"z":0,"joint":1});
    for invalid in [
        json!(["missing"]),
        json!(["push"]),
        json!(["pull", "pull"]),
        json!("[]"),
        json!(false),
    ] {
        seat["links"] = invalid;
        assert!(w.act_with_answer(ID, "assembly_seat", &seat).is_err());
    }
    block(
        &mut w,
        "add_voxel_group_seat",
        json!([1, "driver", 0, 0, 0, 1, r#"["pull"]"#, 0, 0.1, 2.5]),
    );
    for id in [1, 2] {
        assert!(w.act_with_answer(ID, "assembly_mount", &mount).is_err());
        block(
            &mut w,
            "drive_voxel_joint",
            json!([id, "off", 0, 4000, 1400, 75, true]),
        );
    }
    let mounted = w.act_with_answer(ID, "assembly_mount", &mount).unwrap().0;
    let lease = mounted["lease"].as_u64().unwrap();
    assert!(w.act_with_answer(ID, "assembly_mount", &mount).is_err());
    assert!(
        w.act_with_answer(ID, "assembly_joint_remove", &json!({"id":2}))
            .is_err()
    );
    assert!(
        w.act_with_answer(
            ID,
            "assembly_joint_motor",
            &json!({"id":2,"mode":"velocity","target":1})
        )
        .is_err()
    );
    let mut command = json!({"actor":"player","lease":lease,"seq":1});
    for invalid in [
        json!([0.5, 1]),
        json!([0.5]),
        json!([0.5, 0, "bad"]),
        json!("["),
        json!("[0,1e300]"),
    ] {
        command["targets"] = invalid;
        assert!(
            w.act_with_answer(ID, "assembly_pilot_input", &command)
                .is_err(),
            "{command}"
        );
        stopped(&mut w);
    }
    command["targets"] = json!([0.5, -0.5]);
    w.act_with_answer(ID, "assembly_pilot_input", &command)
        .unwrap();
    command["targets"] = json!([0., 0.]);
    assert!(
        w.act_with_answer(ID, "assembly_pilot_input", &command)
            .is_err()
    );
    let initial = live(&mut w);
    assert_eq!(initial[0]["motor"]["target"], 0.5);
    assert_eq!(initial[1]["motor"]["target"], -0.5);
    let events = block(&mut w, "drive_voxel_pilot_group", json!(["[0.5,0.25]"]));
    assert_eq!(
        events
            .iter()
            .filter(|o| matches!(
                o,
                Outcome::Effect {
                    effect: Effect::MeshJoint(_),
                    ..
                }
            ))
            .count(),
        1
    );
    let active = live(&mut w);
    assert_eq!(active[1]["motor"]["target"], 0.25);
    let save = w.query(ID, "world.save", &json!({})).unwrap();
    assert_eq!(
        save["state"]["assemblies"][0]["seats"][0]["links"],
        json!([2])
    );
    for joint in save["state"]["joints"].as_array().unwrap() {
        assert_eq!(joint["motor"]["mode"], "off");
    }
    assert_eq!(live(&mut w), active);
    for _ in 0..12 {
        w.act_with_answer(ID, "hook.tick", &json!({"dt":1./60.}))
            .unwrap();
    }
    stopped(&mut w);
    assert_eq!(
        w.query(ID, "pilot_status", &json!({})).unwrap()["timed_out"],
        true
    );
    block(&mut w, "drive_voxel_pilot_group", json!(["[0.25,0.5]"]));
    block(&mut w, "drive_voxel_pilot", json!(["off", 0]));
    stopped(&mut w);
    block(&mut w, "drive_voxel_pilot_group", json!(["[-0.25,-0.5]"]));
    epoch.store(2, Ordering::Relaxed);
    command["seq"] = json!(10);
    assert!(
        w.act_with_answer(ID, "assembly_pilot_input", &command)
            .is_err()
    );
    w.act_with_answer(ID, "hook.tick", &json!({"dt":1./60.}))
        .unwrap();
    stopped(&mut w);
    let mut damaged = save.clone();
    damaged["state"]["assemblies"][0]["seats"][0]["links"] = json!([1]);
    assert!(w.act_with_answer(ID, "world.restore", &damaged).is_err());
    w.act_with_answer(ID, "world.restore", &save).unwrap();
    stopped(&mut w);
    assert_eq!(
        w.query(ID, "pilot_status", &json!({})).unwrap()["seated"],
        false
    );
    block(&mut w, "remove_voxel_joint", json!([2]));
    let after = w.query(ID, "world.save", &json!({})).unwrap();
    let seat = &after["state"]["assemblies"][0]["seats"][0];
    assert_eq!(seat["joint"], 0);
    assert!(seat["links"].is_null() || seat["links"] == json!([]));
    assert!(w.act_with_answer(ID, "assembly_mount", &mount).is_err());
    json!([save, active, after])
}

#[test]
fn grouped_slider_blocks_share_one_lease_and_coast_on_restore() {
    let epoch = Arc::new(AtomicU64::new(1));
    let module = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::new(),
            pilot_service(&epoch),
        )
    }
    .unwrap();
    let native = exercise(CodeModule::Native(module), &epoch);
    let Some(path) = build_wasm() else { return };
    let module = PortableModule::load(
        &std::fs::read(path).unwrap(),
        &PortableEntry {
            module: "portable/voxel.wasm".into(),
            memory_limit_mib: 256,
            call_limit_ms: 10000,
        },
        BTreeSet::new(),
        pilot_service(&epoch),
    )
    .unwrap();
    assert_eq!(
        native,
        exercise(CodeModule::Portable(Box::new(module)), &epoch)
    );
}

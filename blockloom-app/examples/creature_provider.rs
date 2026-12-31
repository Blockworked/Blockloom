//! Exercise a caller-supplied native provider with an isolated, in-memory world.
use blockloom_core::creature_kit::provider::{ACTOR_LIMIT, Assemblies, Frame};
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{native::NativeModule, services::HostServices, storage::MemoryStore};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, sync::Arc};

fn frame(name: &str, side: f32) -> Frame {
    Frame {
        name: name.into(),
        bearing: [0; 3],
        point: [side, 0.25, 0.5],
        axis: [0., 0., 1.],
    }
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("Missing provider: supply the trusted native VOXEL library path")?;
    let require = args.next().as_deref() == Some("--require-actor");
    let m = NativeModule::load(
        Path::new(&path),
        BTreeSet::from([Capability::ProjectStorage]),
        HostServices::new("0.0.1")
            .with_save_store(Arc::new(MemoryStore::new()))
            .for_plugin("com.blockworked.voxel"),
    )?;
    let call = |op: &str, args: Value| m.call_json(op, &args).map_err(|e| format!("{op}: {e:?}"));
    let mut provider = Assemblies(call);
    call(
        "world.start",
        json!({"resources":[{"type_id":"world","payload":{"preset":"empty","size":[16,16,16]}}]}),
    )?;
    for x in [4, 5, 9] {
        call("set", json!({"x":x,"y":4,"z":4,"material":"stone"}))?;
    }
    let cell = provider.carve([4; 3], [0, 4, 0], [8, 8, 8], 0)?;
    assert_eq!(cell.count(), 256);
    assert!(cell.occupied([0, 3, 7]));
    assert!(!cell.occupied([0, 4, 7]));
    let save = || call("world.save", json!({}));
    let before = save()?;
    assert!(provider.carve([4; 3], [0, 0, 0], [1, 1, 1], 0).is_err());
    assert!(save()? == before);
    for (x, label) in [(4, "head"), (5, "parcel"), (9, "remote")] {
        call(
            "assemble",
            json!({"x1":x,"y1":4,"z1":4,"x2":x,"y2":4,"z2":4,"label":label}),
        )?;
    }
    for id in [2, 3] {
        call("assembly_authority", json!({"id":id,"authority":"dynamic"}))?;
    }
    let ray = |y: f32| {
        call(
            "assembly_cast",
            json!({"id":1,"x":4.5,"y":y,"z":3.,"dx":0,"dy":0,"dz":1,"reach":4}),
        )
    };
    let check_mask = || -> Result<(), String> {
        if ray(4.25)?["hit"] != true || ray(4.75)?["hit"] != false {
            return Err(
                "Carved host did not survive assembly: check the member mask and assembly_cast"
                    .into(),
            );
        }
        Ok(())
    };
    check_mask()?;
    let grip = provider.bind(1, frame("grip", 1.))?;
    let item = provider.bind(2, frame("held", 0.))?;
    let remote = provider.bind(3, frame("remote", 0.))?;
    assert!(provider.attach("gap", &grip, &remote).is_err());
    let first = provider.attach("hold", &grip, &item)?;
    assert!(provider.solved_tick(&first)?.is_none());
    let held = save()?;
    assert!(provider.attach("again", &grip, &item).is_err());
    assert!(save()? == held);
    provider.release(&first)?;
    assert!(provider.release(&first).is_err());
    let next = provider.attach("hold", &grip, &item)?;
    let snapshot = save()?;
    call("world.restore", snapshot.clone())?;
    check_mask()?;
    let restored = save()?;
    assert!(provider.release(&next).is_err());
    assert!(save()? == restored);
    let joints = call("assembly_joints", json!({}))?;
    assert_eq!(joints["joints"].as_array().unwrap().len(), 1);
    let j = &joints["joints"][0];
    call(
        "assembly_joint_remove",
        json!({"id":j["id"],"expected":j["version"]}),
    )?;
    let before = save()?;
    let actor =
        blockloom_core::project::Actor::blank("Package", blockloom_core::scene::Mode::ThreeD);
    let failure = call(
        "assembly_join",
        json!({"name":"actor_hold","kind":"fixed","a":1,"socket_a":"grip","b":actor.id,"socket_b":"held"}),
    );
    if failure.is_ok() {
        return Err(
            "Actor endpoint accepted: inspect native ownership and add a solver test".into(),
        );
    }
    assert!(save()? == before);
    println!(
        "{}",
        json!({"library":path,"host_eighths":cell.count(),"solid_ray":true,"notch_ray":false,"restored_mask":true,
        "socket_gap_rejected":true,"duplicate_refused":true,"joint_roundtrip":true,"stale_release_refused":true,
        "solver_observed":false,"actor_joint_error":failure.unwrap_err(),"unchanged_after_refusal":true})
    );
    if require {
        return Err(ACTOR_LIMIT.into());
    }
    Ok(())
}

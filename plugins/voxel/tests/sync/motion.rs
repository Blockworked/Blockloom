//! Follow the same moving workshop without giving the guest permission to drive.

use super::*;

fn projected(host: &NativeModule) -> Value {
    let mut save = state(host);
    save["ticks"] = json!({"now":0,"queue":[]});
    for body in save["assemblies"].as_array_mut().unwrap() {
        body["ticks"] = json!([]);
    }
    save
}

fn next(host: &NativeModule, previous: &Value) -> Value {
    call(
        host,
        "sync.sections",
        json!({"since":previous["revision"],"generation":previous["generation"]}),
    )
}

fn workshop(host: &NativeModule) -> u64 {
    pocket(host, -1);
    call(
        host,
        "set",
        json!({"x":0,"y":2,"z":3,"material":"corner[facing=east]"}),
    );
    call(
        host,
        "assemble",
        json!({"x1":-1,"y1":2,"z1":3,"x2":0,"y2":2,"z2":3,"label":"workshop"}),
    )["id"]
        .as_u64()
        .unwrap()
}

fn keys(packet: &Value) -> Vec<&str> {
    packet["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["key"].as_str().unwrap())
        .collect()
}

fn poses(host: &NativeModule, previous: &Value) -> Value {
    for tick in 1..=6 {
        call(host, "hook.tick", json!({"tick":tick,"dt":1./60.}));
    }
    let packet = next(host, previous);
    assert_eq!(keys(&packet), ["poses"]);
    assert!(!packet.to_string().contains("\"carved\""));
    packet
}

#[test]
fn a_late_join_sees_the_same_moving_grid_and_follows_pose_only_updates() {
    let host = start(&signed());
    let guest = start(&signed());
    let id = workshop(&host);
    let initial = sync(&host, &guest, 0, None);
    assert_eq!(projected(&host), state(&guest));
    assert!(keys(&initial).contains(&"members"));
    let origin = state(&host);
    assert_ne!(origin["ticks"], state(&guest)["ticks"]);
    assert_ne!(
        origin["assemblies"][0]["ticks"],
        state(&guest)["assemblies"][0]["ticks"]
    );
    let trip = json!({"id":id,"dx":0,"dy":0,"dz":2,"turn":36,"seconds":0.5,"return_home":true});
    call(&host, "assembly_trip", trip.clone());
    let mut last = initial;
    for _ in 0..4 {
        last = poses(&host, &last);
        let applied = call(&guest, "sync.apply", last.clone());
        let effects = applied["effects"].as_array().unwrap();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0]["effect"], "mesh_pose");
        assert_eq!(effects[0]["name"], "assembly/1");
        assert_eq!(state(&guest), projected(&host));
    }
    let late = start(&signed());
    sync(&host, &late, 0, None);
    assert_ne!(state(&host), origin);
    assert_eq!(state(&late), projected(&host));
    assert!(late.call_json("assembly_trip", &trip).is_err());
    let stale = last.clone();
    for _ in 4..10 {
        last = poses(&host, &last);
        for client in [&guest, &late] {
            call(client, "sync.apply", last.clone());
            for old in [&last, &stale] {
                assert_eq!(
                    call(client, "sync.apply", old.clone())["effects"],
                    json!([])
                );
            }
            assert_eq!(state(client), projected(&host));
        }
    }
    assert_eq!(state(&host), origin);
    assert!(keys(&next(&host, &last)).is_empty());
    call(&host, "dock", json!({"id":id}));
    let docked = next(&host, &last);
    for client in [&guest, &late] {
        let applied = call(client, "sync.apply", docked.clone());
        assert!(
            applied["effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["effect"] == "remove_mesh" && e["name"] == "assembly/1")
        );
        assert_eq!(state(client), projected(&host));
    }
    assert_eq!(state(&host)["next_ids"]["assembly"], 2);
}

#[test]
fn malformed_motion_and_stale_body_identity_leave_both_grids_alone() {
    let host = start(&signed());
    let guest = start(&signed());
    let initial = sync(&host, &guest, 0, None);
    let id = workshop(&host);
    let changed = next(&host, &initial);
    let first = state(&guest);
    for missing in ["members", "poses"] {
        let mut partial = changed.clone();
        partial["sections"]
            .as_array_mut()
            .unwrap()
            .retain(|s| s["key"] != missing);
        assert!(
            guest.call_json("sync.apply", &partial).is_err(),
            "{missing}"
        );
        assert_eq!(state(&guest), first);
    }
    call(&guest, "sync.apply", changed.clone());
    call(
        &host,
        "assembly_trip",
        json!({"id":id,"dx":0,"dy":0,"dz":1,"turn":36,"seconds":2,"return_home":false}),
    );
    call(&host, "hook.tick", json!({"tick":1,"dt":0.1}));
    call(&host, "set", json!({"x":1,"y":1,"z":1,"material":"wood"}));
    let packet = next(&host, &changed);
    let before = state(&guest);
    for (path, bad) in [
        ("/id", json!(2)),
        ("/incarnation", json!(2)),
        ("/revision", json!(0)),
        ("/rotation", json!([0, 0, 0, 0])),
        ("/trip/elapsed", json!(100.0)),
        ("/position/2", json!(9.0)),
    ] {
        let mut evil = packet.clone();
        let poses = evil["sections"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|e| e["key"] == "poses")
            .unwrap();
        *poses["data"]["assemblies"][0].pointer_mut(path).unwrap() = bad;
        assert!(guest.call_json("sync.apply", &evil).is_err(), "{path}");
        assert_eq!(state(&guest), before);
    }
    let mut bad = packet.clone();
    let terrain = bad["sections"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["key"] != "poses")
        .unwrap();
    terrain["data"]["runs"] = json!([]);
    assert!(guest.call_json("sync.apply", &bad).is_err());
    assert_eq!(state(&guest), before);
    call(&guest, "sync.apply", packet);
    assert_eq!(state(&guest), projected(&host));
}

#[test]
fn sockets_splits_and_held_cargo_are_projected_without_exposing_inventories() {
    let settings = json!({"size":[32,16,32],"preset":"empty",
        "blocks":[r#"{"name":"chest","id":40,"entity":{"kind":"chest","slots":4}}"#]});
    let host = start(&settings);
    let guest = start(&settings);
    call(
        &host,
        "fill",
        json!({"x1":5,"y1":3,"z1":3,"x2":8,"y2":3,"z2":3,"material":"wood"}),
    );
    call(&host, "set", json!({"x":5,"y":4,"z":3,"material":"chest"}));
    call(
        &host,
        "add_items",
        json!({"x":5,"y":4,"z":3,"item":"private pears","count":7}),
    );
    let id = call(
        &host,
        "assemble",
        json!({"x1":5,"y1":3,"z1":3,"x2":8,"y2":4,"z2":3,"label":"bar"}),
    )["id"]
        .clone();
    let initial = sync(&host, &guest, 0, None);
    assert!(!initial.to_string().contains("private pears"));
    assert!(state(&host).to_string().contains("private pears"));
    assert_eq!(state(&guest)["assemblies"][0]["entities"], json!([]));
    call(
        &host,
        "assembly_socket",
        json!({"id":id,"name":"tip","x":2,"y":0,"z":0,"px":2.5,"py":0.5,"pz":0.5}),
    );
    let socket = next(&host, &initial);
    assert_eq!(keys(&socket), ["members", "poses"]);
    call(&guest, "sync.apply", socket.clone());
    assert_eq!(state(&guest)["assemblies"][0]["sockets"][0]["name"], "tip");
    call(
        &host,
        "assembly_split",
        json!({"id":id,"axis":"x","at":2,"label":"tip"}),
    );
    let split = next(&host, &socket);
    assert!(!split.to_string().contains("private pears"));
    call(&guest, "sync.apply", split);
    let mut projected = state(&host);
    for body in projected["assemblies"].as_array_mut().unwrap() {
        body["entities"] = json!([]);
        body["ticks"] = json!([]);
    }
    assert_eq!(state(&guest), projected);
    assert_eq!(projected["assemblies"][1]["sockets"][0]["name"], "tip");
}

#[test]
fn fragments_and_retired_ids_survive_late_join_and_cannot_be_reused() {
    let host = start(&signed());
    let guest = start(&signed());
    call(&host, "set", json!({"x":5,"y":4,"z":3,"material":"wood"}));
    let result = call(
        &host,
        "fracture",
        json!({"x1":0,"y1":0,"z1":0,"x2":12,"y2":7,"z2":7}),
    );
    assert_eq!(result["detached_cells"], 1);
    let live = sync(&host, &guest, 0, None);
    assert_eq!(state(&guest), projected(&host));
    call(
        &host,
        "fragment_set",
        json!({"id":1,"x":0,"y":0,"z":0,"material":"air"}),
    );
    let retired = next(&host, &live);
    call(&guest, "sync.apply", retired.clone());
    let checkpoint = state(&host);
    assert_eq!(state(&guest), checkpoint);
    let late = start(&signed());
    sync(&host, &late, 0, None);
    assert_eq!(state(&late), checkpoint);
    let mut reused = retired.clone();
    let stamp = retired["revision"].as_u64().unwrap() + 1;
    reused["identity"]["revision"] = json!(stamp);
    reused["identity"]["members"] = json!({"members":stamp,"poses":stamp});
    for entry in reused["sections"].as_array_mut().unwrap() {
        entry["revision"] = json!(stamp);
        entry["data"] = live["sections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["key"] == entry["key"])
            .unwrap()["data"]
            .clone();
    }
    assert!(guest.call_json("sync.apply", &reused).is_err());
    assert_eq!(state(&guest), checkpoint);
}

#[test]
fn a_rejoining_guest_sees_a_split_lift_without_reviving_its_driver() {
    let settings = json!({"size":[16,16,16],"preset":"empty"});
    let host = start(&settings);
    let guest = start(&settings);
    call(
        &host,
        "fill",
        json!({"x1":1,"y1":1,"z1":1,"x2":6,"y2":1,"z2":1,"material":"stone"}),
    );
    for (id, x, local, face, label) in [(1, 1, 2, "east", "base"), (2, 4, 0, "west", "deck")] {
        call(
            &host,
            "assemble",
            json!({"x1":x,"y1":1,"z1":1,"x2":x+2,"y2":1,"z2":1,"label":label}),
        );
        call(
            &host,
            "assembly_socket",
            json!({"id":id,"name":"pin","x":local,"y":0,"z":0,"face":face}),
        );
    }
    call(
        &host,
        "assembly_authority",
        json!({"id":2,"authority":"dynamic"}),
    );
    let hinge = json!({"a":2,"socket_a":"pin","b":1,"socket_b":"pin","name":"lift"});
    call(&host, "assembly_join", hinge.clone());
    call(
        &host,
        "assembly_seat",
        json!({"id":1,"name":"driver","x":1,"y":0,"z":0,"joint":1}),
    );
    let initial = sync(&host, &guest, 0, None);
    assert_eq!(projected(&host), state(&guest));
    call(
        &host,
        "assembly_joint_motor",
        json!({"id":1,"mode":"velocity","target":36}),
    );
    let motor = next(&host, &initial);
    assert_eq!(keys(&motor), ["members", "poses"]);
    let before = state(&guest);
    for (path, val) in [
        ("/assemblies/0/sockets/0/anchor/0", json!(0.875)),
        ("/joints/0/name", json!("other")),
    ] {
        let mut bad = motor.clone();
        *bad["sections"][0]["data"].pointer_mut(path).unwrap() = val;
        assert!(guest.call_json("sync.apply", &bad).is_err(), "{path}");
        assert_eq!(state(&guest), before);
    }
    call(&guest, "sync.apply", motor.clone());
    assert_eq!(projected(&host), state(&guest));
    assert!(
        guest
            .call_json("assembly_joint_remove", &json!({"id":1}))
            .is_err()
    );
    call(
        &host,
        "assembly_split",
        json!({"id":2,"axis":"x","at":2,"label":"edge"}),
    );
    let split = next(&host, &motor);
    call(&guest, "sync.apply", split.clone());
    let late = start(&settings);
    sync(&host, &late, 0, None);
    call(&host, "assembly_join", hinge);
    let rejoined = next(&host, &split);
    for client in [&guest, &late] {
        call(client, "sync.apply", rejoined.clone());
        assert_eq!(
            call(client, "sync.apply", motor.clone())["effects"],
            json!([])
        );
        let save = state(client);
        assert_eq!(save, projected(&host));
        assert_eq!(save["joints"][0]["id"], 2);
        assert_eq!(save["assemblies"][0]["seats"][0]["joint"], 0);
    }
}

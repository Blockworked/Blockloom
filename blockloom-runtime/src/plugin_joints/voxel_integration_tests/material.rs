//! Host, VOXEL and Rapier together. Integrate the dry cuboid and parcel independently.

mod observer;

use super::*;
use bevy_rapier3d::rapier::dynamics::RigidBody;
use blockloom_plugin_api::mesh::MeshMass;

const ORIGINS: [Vec3; 2] = [Vec3::ZERO, Vec3::new(11.0, 8.5, 9.75)];
const PORT: Vec3 = Vec3::new(1.5, 1.5, 0.5);

#[derive(Default)]
struct Balance {
    mass: f32,
    p: Vec3,
    h: [Vec3; 2],
    k: f32,
}

impl Balance {
    fn add(&mut self, kg: f32, point: Vec3, velocity: Vec3) {
        self.mass += kg;
        self.p += kg * velocity;
        for (h, origin) in self.h.iter_mut().zip(ORIGINS) {
            *h += (point - origin).cross(kg * velocity);
        }
        self.k += 0.5 * kg * velocity.length_squared();
    }

    fn add_solver(&mut self, body: &RigidBody) {
        self.add(body.mass(), body.center_of_mass(), body.linvel());
        let local = body
            .mass_properties()
            .local_mprops
            .reconstruct_inertia_matrix();
        let spin = *body.rotation() * (local * (body.rotation().inverse() * body.angvel()));
        for h in &mut self.h {
            *h += spin;
        }
        self.k += 0.5 * spin.dot(body.angvel());
    }

    fn check(&self, event: &str, other: &Self, loss: f32) {
        let m = self.mass;
        eprintln!(
            "{event} residuals at {m} kg, P {} kg m/s, H {:?} kg m²/s, K {} J, loss {loss} J",
            self.p.distance(other.p),
            [0, 1].map(|i| self.h[i].distance(other.h[i])),
            self.k - other.k - loss
        );
        assert!((m - other.mass).abs() < m * 1e-5);
        assert!(
            self.p.distance(other.p) < m * 2e-5,
            "{:?} {:?}",
            self.p,
            other.p
        );
        for (n, (a, b)) in self.h.iter().zip(other.h).enumerate() {
            let residual = a.distance(b);
            assert!(
                residual < m * 2e-4,
                "origin {n} residual {residual} at {m} kg: {a:?} {b:?}"
            );
        }
        assert!(
            (self.k - other.k - loss).abs() < m * 2e-4,
            "{} {} {loss}",
            self.k,
            other.k
        );
    }
}

// Two Gauss nodes per axis integrate all quadratic moments of a uniform box.
fn cuboid(center: Vec3, half: Vec3, dry: f32, load: f32) -> Vec<(Vec3, f32)> {
    let mut nodes = Vec::new();
    for i in 0..8 {
        let signs = Vec3::from_array([1, 2, 4].map(|bit| if bit & i == 0 { -1. } else { 1. }));
        nodes.push((center + signs * half / 3_f32.sqrt(), dry / 8.));
    }
    nodes.push((PORT, load));
    nodes
}

fn verify_inertia(raw: &RigidBody, nodes: &[(Vec3, f32)]) {
    let props = &raw.mass_properties().local_mprops;
    let mut moment = Vec3::ZERO;
    let mut inertia = Mat3::ZERO;
    for &(point, kg) in nodes {
        moment += point * kg;
        let r = point - props.local_com;
        for (i, axis) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            *inertia.col_mut(i) += kg * r.cross(axis.cross(r));
        }
    }
    assert!(moment.distance(props.local_com * raw.mass()) < raw.mass() * 1e-5);
    let residual = props.reconstruct_inertia_matrix() - inertia;
    for c in residual.to_cols_array() {
        assert!(c.abs() < raw.mass() * 1e-4, "inertia residual {residual:?}");
    }
}

fn read(app: &mut App, id: u64) -> (Entity, RigidBody) {
    let world = app.world_mut();
    let member =
        world.resource::<PluginMeshes>().members[&(VOXEL.into(), format!("assembly/{id}"))].entity;
    let handle = world.get::<rp::RapierRigidBodyHandle>(member).unwrap().0;
    let raw = world
        .query::<&rp::RapierRigidBodySet>()
        .single(world)
        .unwrap()
        .bodies[handle]
        .clone();
    (member, raw)
}

fn row(app: &mut App, id: u64) -> Value {
    let list = query(app, "assemblies", &json!({}));
    list["assemblies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap()
        .clone()
}

fn request(member: &Value, amount: i64) -> Value {
    let mut req = json!({"id":member["id"],"owner":"cistern","expected":member["version"],
        "expected_pose":member["pose"],"amount":amount,"sequence":member["tank"]["revision"]});
    if amount > 0 {
        req["velocity"] = json!([3., -2., 5.]);
    }
    req
}

fn queued(app: &App) -> MeshMass {
    let mut masses = app
        .world()
        .non_send::<Engine>()
        .plugins
        .meshes
        .iter()
        .filter_map(|op| match op {
            MeshOp::Mass { plugin, mass } if plugin == VOXEL => Some(mass.clone()),
            _ => None,
        });
    let mass = masses.next().expect("one mass update");
    assert!(masses.next().is_none());
    mass
}

fn lift(app: &mut App) {
    lift_at(app, [3, 1, 1]);
}

fn lift_at(app: &mut App, cell: [i32; 3]) {
    for x in 8..12 {
        for z in 9..11 {
            for y in 8..10 {
                act(app, "set", json!({"x":x,"y":y,"z":z,"material":"wood"}));
            }
        }
    }
    act(
        app,
        "assemble",
        json!({"x1":8,"x2":11,"y1":8,"y2":9,"z1":9,"z2":10,"authority":"dynamic",
        "tank":{"owner":"cistern","capacity":5000000,"grams_per_unit":1,"cell":cell}}),
    );
    assert!(try_act_scoped(app, "world.save", json!({})).is_err());
    step(app, 3);
    let member = row(app, 1);
    assert_eq!(member["tank"]["installed"], true, "{member}");
}

fn weightless(cell: [i32; 3]) -> App {
    let mut app = voxel_app();
    for mut config in app
        .world_mut()
        .query::<&mut rp::RapierConfiguration>()
        .iter_mut(app.world_mut())
    {
        config.gravity = Vec3::ZERO;
    }
    lift_at(&mut app, cell);
    app
}

fn spinning() -> App {
    let mut app = weightless([3, 1, 1]);
    let mut state = query(&mut app, "world.save", &json!({}));
    assert_eq!(state["state"]["version"], 12);
    let body = &mut state["state"]["assemblies"][0];
    body["position"] = json!([10., 8., 10.]);
    body["rotation"] = json!(
        Quat::from_axis_angle(Vec3::new(2., -1., 4.).normalize(), 37_f32.to_radians()).to_array()
    );
    body["velocity"] = json!([1.25, -2.5, 0.75]);
    body["angular_velocity"] = json!([-0.33, 1.17, 0.94]);
    act(&mut app, "world.restore", state);
    step(&mut app, 2);
    app
}

fn vec3(v: &Value) -> Vec3 {
    Vec3::from_array(serde_json::from_value(v.clone()).unwrap())
}

#[derive(Resource, Default)]
struct BeforeStep(Option<(Vec3, Vec3)>);

fn read_twist(
    query: Query<&rp::RapierRigidBodyHandle, With<crate::plugin_meshes::MaterialLoad>>,
    context: Query<&rp::RapierRigidBodySet>,
    mut twist: ResMut<BeforeStep>,
) {
    if let Ok(handle) = query.single() {
        let body = &context.single().unwrap().bodies[handle.0];
        twist.0 = Some((body.linvel(), body.angvel()));
    }
}

fn observe_twist(app: &mut App) {
    app.init_resource::<BeforeStep>().add_systems(
        FixedUpdate,
        read_twist
            .after(rp::PhysicsSet::SyncBackend)
            .before(rp::PhysicsSet::StepSimulation),
    );
}

#[test]
fn material_intake_split_reopen_and_drain_keep_custody_and_rigid_moments() {
    let mut app = spinning();
    observe_twist(&mut app);
    let (first, dry) = read(&mut app, 1);
    let m = dry.mass();
    let half = Vec3::new(2., 1., 1.);
    verify_inertia(&dry, &cuboid(Vec3::Y, half, m, 0.));
    let source = row(&mut app, 1);
    let command = request(&source, 4_800_000);
    act(&mut app, "assembly_transfer", command.clone());
    act(&mut app, "assembly_transfer", command.clone());
    let update = queued(&app);
    assert_eq!(update.after_tick, source["solver_tick"]);
    let pending = row(&mut app, 1);
    assert_eq!(pending["tank"]["pending"], 1);
    assert_eq!(pending["tank"]["stored"], 0);
    assert!(try_act_scoped(&mut app, "world.save", json!({})).is_err());
    assert!(
        try_act_scoped(
            &mut app,
            "assembly_split",
            json!({"id":1,"at":2,
        "expected":source["version"],"expected_pose":source["pose"]})
        )
        .is_err()
    );
    let mut before = Balance::default();
    before.add_solver(&dry);
    before.add(4800., *dry.position() * PORT, vec3(&command["velocity"]));
    let mut projected = Balance::default();
    let center = *dry.position() * Vec3::from(update.center);
    let nodes = cuboid(Vec3::Y, half, m, 4800.);
    for &(local, kg) in &nodes {
        let point = *dry.position() * local;
        let u =
            Vec3::from(update.velocity) + Vec3::from(update.angular_velocity).cross(point - center);
        projected.add(kg, point, u);
    }
    step(&mut app, 1);
    let (same, loaded) = read(&mut app, 1);
    assert_eq!(same, first);
    verify_inertia(&loaded, &nodes);
    assert!((loaded.mass() - m - 4800.).abs() < 0.01);
    assert!(
        loaded.linvel().distance(Vec3::from(update.velocity)) < 1e-5,
        "{:?} {:?}",
        loaded.linvel(),
        update.velocity
    );
    // Compare the installed twist before the gyroscopic correction of free spin.
    let (installed_v, installed_w) = app.world().resource::<BeforeStep>().0.unwrap();
    assert!(installed_v.distance(Vec3::from(update.velocity)) < 1e-5);
    assert!(installed_w.distance(Vec3::from(update.angular_velocity)) < 1e-5);
    assert!(loaded.gyroscopic_forces_enabled());
    let inertia = loaded
        .mass_properties()
        .local_mprops
        .reconstruct_inertia_matrix();
    let spin = |q: Quat, v: Vec3| (inertia * (q.inverse() * v)).length();
    let h_old = spin(*dry.rotation(), installed_w);
    let h_new = spin(*loaded.rotation(), loaded.angvel());
    eprintln!(
        "intake pre-solve {installed_w:?}, post-solve {:?}, angular momentum magnitude {h_old} -> {h_new}",
        loaded.angvel()
    );
    assert!((h_old - h_new).abs() < h_old * 1e-5);
    let full = row(&mut app, 1);
    let tank = &full["tank"];
    assert_eq!(tank["stored"], 4_800_000, "{tank}");
    assert_eq!(tank["remaining"], 200_000);
    let receipt = &tank["receipt"];
    assert_eq!(receipt["tick"], update.after_tick);
    assert_eq!(receipt["accepted_tick"], update.after_tick + 1);
    let loss = receipt["dissipated_j"].as_f64().unwrap() as f32;
    assert!(loss > 0.);
    assert_eq!(receipt["work_j"], 91_200.);
    assert!(vec3(&receipt["point"]).distance(*dry.position() * PORT) < 1e-5);
    before.check("intake", &projected, loss);
    act(&mut app, "assembly_transfer", command.clone());
    assert!(app.world().non_send::<Engine>().plugins.meshes.is_empty());

    act(
        &mut app,
        "assembly_split",
        json!({"id":1,"axis":"x","at":2,
        "expected":full["version"],"expected_pose":full["pose"]}),
    );
    let mut parent = Balance::default();
    parent.add_solver(&loaded);
    let mut pieces = Balance::default();
    let left = cuboid(Vec3::Y - Vec3::X, Vec3::ONE, m / 2., 0.);
    let right = cuboid(Vec3::Y + Vec3::X, Vec3::ONE, m / 2., 4800.);
    for op in &app.world().non_send::<Engine>().plugins.meshes {
        let MeshOp::Put { mesh, .. } = op else {
            continue;
        };
        let body = mesh.body.as_ref().unwrap();
        let com = Vec3::from(mesh.origin)
            + Quat::from_array(body.rotation)
                * Vec3::from(mesh.member.as_ref().unwrap().center_of_mass.unwrap());
        let u = Vec3::from(body.velocity);
        assert!(u.distance(loaded.velocity_at_point(com)) < 1e-5);
        let points = if mesh.name == "assembly/1" {
            &left
        } else {
            &right
        };
        for &(local, kg) in points {
            let witness = *loaded.position() * local;
            let v = u + Vec3::from(body.angular_velocity).cross(witness - com);
            assert!(v.distance(loaded.velocity_at_point(witness)) < 1e-5);
            pieces.add(kg, witness, v);
        }
    }
    parent.check("split", &pieces, 0.);
    step(&mut app, 2);
    let (low, empty) = read(&mut app, 1);
    assert_ne!(low, first);
    let (_, high) = read(&mut app, 2);
    verify_inertia(&empty, &left);
    verify_inertia(&high, &right);
    assert!((empty.mass() + high.mass() - loaded.mass()).abs() < 0.01);
    assert!(row(&mut app, 1).get("tank").is_none());
    assert_eq!(row(&mut app, 2)["tank"]["cell"], json!([1, 1, 1]));

    let saved = query(&mut app, "world.save", &json!({}));
    let bytes = serde_json::to_vec(&saved).unwrap();
    act(
        &mut app,
        "world.restore",
        serde_json::from_slice(&bytes).unwrap(),
    );
    assert_eq!(row(&mut app, 2)["tank"]["installed"], false);
    step(&mut app, 2);
    let restored = row(&mut app, 2);
    assert_eq!(restored["tank"]["stored"], 4_800_000);
    act(&mut app, "assembly_transfer", command);
    assert!(app.world().non_send::<Engine>().plugins.meshes.is_empty());
    assert_eq!(row(&mut app, 2)["tank"]["receipt"], *receipt);
    let (_, old) = read(&mut app, 2);
    verify_inertia(&old, &right);
    act(
        &mut app,
        "assembly_transfer",
        request(&restored, -4_800_000),
    );
    let drain = queued(&app);
    let port = *old.position() * PORT;
    let exit = old.velocity_at_point(port);
    let mut old_state = Balance::default();
    old_state.add_solver(&old);
    let mut drained = Balance::default();
    let center = *old.position() * Vec3::from(drain.center);
    for (local, kg) in cuboid(Vec3::Y + Vec3::X, Vec3::ONE, m / 2., 0.) {
        let point = *old.position() * local;
        let v =
            Vec3::from(drain.velocity) + Vec3::from(drain.angular_velocity).cross(point - center);
        assert!(v.distance(old.velocity_at_point(point)) < 1e-5);
        drained.add(kg, point, v);
    }
    drained.add(4800., port, exit);
    old_state.check("drain", &drained, 0.);
    step(&mut app, 1);
    let done = row(&mut app, 2);
    assert_eq!(done["tank"]["stored"], 0, "{done}");
    assert_eq!(done["tank"]["remaining"], 5_000_000);
    let drain_receipt = &done["tank"]["receipt"];
    assert_eq!(drain_receipt["accepted_tick"], drain.after_tick + 1);
    assert_eq!(drain_receipt["dissipated_j"], 0.);
    assert_eq!(drain_receipt["intake_units"], 4_800_000);
    assert_eq!(drain_receipt["returned_units"], 4_800_000);
    assert!((drain_receipt["total_dissipated_j"].as_f64().unwrap() as f32 - loss).abs() < 0.01);
    assert!(vec3(&drain_receipt["velocity"]).distance(exit) < 1e-5);
    let (_, unloaded) = read(&mut app, 2);
    assert!((unloaded.mass() - m / 2.).abs() < 0.01);
    assert!(unloaded.linvel().distance(Vec3::from(drain.velocity)) < 1e-5);
}

#[test]
fn material_same_step_restore_and_relift_ignores_the_retired_solver_member() {
    let mut app = voxel_app();
    for x in [4, 21] {
        act(
            &mut app,
            "fill",
            json!({"x1":x,"x2":x+3,"y1":8,"y2":8,"z1":8,"z2":9,"material":"wood"}),
        );
    }
    let initial = query(&mut app, "world.save", &json!({}));
    let spec = |x: i32, owner: &str| {
        json!({"x1":x,"x2":x+3,"y1":8,"y2":8,"z1":8,"z2":9,
        "owner":owner,"capacity":5000000,"grams_per_unit":1,"x":3,"y":0,"z":1})
    };
    act(&mut app, "tank_lift", spec(4, "retired"));
    step(&mut app, 20);
    let first = row(&mut app, 1);
    let (old, _) = read(&mut app, 1);
    assert_eq!(first["tank"]["installed"], true);
    assert!(vec3(&first["position"]).y < 8.);
    act(&mut app, "world.restore", initial);
    act(&mut app, "tank_lift", spec(21, "cistern"));
    let ready = |app: &mut App| {
        query(
            app,
            "tank_read",
            &json!({"owner":"cistern","field":"ready"}),
        )["value"]
            .clone()
    };
    let fresh = row(&mut app, 1);
    assert_eq!(fresh["solver_tick"], 0);
    assert_eq!(fresh["version"]["collider_generation"], 0);
    assert_eq!(fresh["tank"]["installed"], false);
    assert_eq!(vec3(&fresh["position"]), Vec3::new(23., 8., 9.));
    assert_eq!(ready(&mut app), 0);
    assert!(try_act_scoped(&mut app, "world.save", json!({})).is_err());
    assert!(try_act_scoped(&mut app, "assembly_transfer", request(&fresh, 1_000_000)).is_err());
    step(&mut app, 1);
    let installed = row(&mut app, 1);
    assert_eq!(
        installed["solver_tick"],
        first["solver_tick"].as_u64().unwrap() + 1
    );
    assert_eq!(ready(&mut app), 1);
    assert_ne!(read(&mut app, 1).0, old);
    assert_eq!(vec3(&installed["position"]).x, 23.);
    let saved = query(&mut app, "world.save", &json!({}));
    assert_eq!(
        saved["state"]["assemblies"][0]["tank"]["spec"]["owner"],
        "cistern"
    );
    act(
        &mut app,
        "assembly_transfer",
        request(&installed, 1_000_000),
    );
    step(&mut app, 1);
    assert_eq!(row(&mut app, 1)["tank"]["stored"], 1_000_000);
}

#[test]
fn material_split_refuses_a_dry_piece_below_the_solver_mass_floor() {
    let mut app = voxel_app();
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let resource = &mut engine.project.plugin_resources[0].payload;
        resource["voxel_size"] = json!(0.1);
        resource["palette_density"] = json!([0.75]);
        plugins::scene_changed(&mut engine);
        assert!(engine.plugins.start_error.is_none());
    }
    step(&mut app, 2);
    act(
        &mut app,
        "fill",
        json!({"x1":2,"x2":5,"y1":6,"y2":6,"z1":3,"z2":3,"material":"stone"}),
    );
    act(
        &mut app,
        "tank_lift",
        json!({"x1":2,"x2":5,"y1":6,"y2":6,"z1":3,"z2":3,
        "owner":"cistern","capacity":2,"grams_per_unit":1,"x":2,"y":0,"z":0}),
    );
    step(&mut app, 2);
    let parent = row(&mut app, 1);
    assert!((read(&mut app, 1).1.mass() - 0.003).abs() < 1e-8);
    let saved = query(&mut app, "world.save", &json!({}));
    let split = |at| json!({"id":1,"at":at,"axis":"x","expected":parent["version"],"expected_pose":parent["pose"]});
    assert!(try_act_scoped(&mut app, "assembly_split", split(1)).is_err());
    assert_eq!(query(&mut app, "world.save", &json!({})), saved);
    assert!(app.world().non_send::<Engine>().plugins.meshes.is_empty());
    act(&mut app, "assembly_split", split(2));
    step(&mut app, 1);
    for id in [1, 2] {
        assert!((read(&mut app, id).1.mass() - 0.0015).abs() < 1e-8);
    }
}

#[test]
fn material_reopen_rejects_exchanged_receipts_and_invalid_acceptance_order() {
    let mut app = spinning();
    let seed = query(&mut app, "world.save", &json!({}));
    let submit = |app: &mut App, speed: f32| {
        let mut req = request(&row(app, 1), 500_000);
        req["velocity"] = json!([speed, 0., 0.]);
        act(app, "assembly_transfer", req);
        step(app, 1);
        query(app, "world.save", &json!({}))
    };
    let first = submit(&mut app, 2.);
    act(&mut app, "world.restore", seed);
    step(&mut app, 2);
    let second = submit(&mut app, 4.);
    let receipt = "/state/assemblies/0/tank/receipt";
    let copy = "/state/carriers/0/4";
    assert_ne!(first.pointer(receipt), second.pointer(receipt));
    let mut swapped = second.clone();
    *swapped.pointer_mut(receipt).unwrap() = first.pointer(receipt).unwrap().clone();
    assert!(try_act_scoped(&mut app, "world.restore", swapped).is_err());
    for bad_tick in [true, false] {
        let mut bad = second.clone();
        for path in [receipt, copy] {
            let entry = bad.pointer_mut(path).unwrap();
            if bad_tick {
                entry["accepted_tick"] = entry["tick"].clone();
            } else {
                entry["command"]["velocity"] = json!([20_000., 0., 0.]);
                entry["velocity"] = json!([20_000., 0., 0.]);
                entry["impulse"] = json!([10_000_000., 0., 0.]);
                entry["work_j"] = json!(100_000_000_000.);
                entry["net_work_j"] = entry["work_j"].clone();
            }
        }
        assert!(try_act_scoped(&mut app, "world.restore", bad).is_err());
    }
    assert_eq!(query(&mut app, "world.save", &json!({})), second);
}

#[test]
fn material_tank_rejects_stale_geometry_bad_inventory_and_conflicting_sequences() {
    let mut app = spinning();
    let old = row(&mut app, 1);
    step(&mut app, 1);
    assert!(try_act_scoped(&mut app, "assembly_transfer", request(&old, 100)).is_err());
    let fresh = row(&mut app, 1);
    for amount in [0, -1, 5_000_001, i64::MAX] {
        assert!(try_act_scoped(&mut app, "assembly_transfer", request(&fresh, amount)).is_err());
    }
    for stamp in [
        "epoch",
        "incarnation",
        "revision",
        "material_revision",
        "collider_generation",
    ] {
        let mut req = request(&fresh, 500_000);
        req["expected"][stamp] = json!(0);
        assert!(try_act_scoped(&mut app, "assembly_transfer", req).is_err());
    }
    for (key, value) in [
        ("sequence", json!(2)),
        ("velocity", json!([1e6, 0., 0.])),
        ("owner", json!("bad")),
        ("id", json!(2)),
        ("expected", json!({})),
    ] {
        let mut req = request(&fresh, 500_000);
        req[key] = value;
        assert!(try_act_scoped(&mut app, "assembly_transfer", req).is_err());
    }
    for (op, args) in [
        ("dock", json!({"id":1})),
        (
            "assembly_authority",
            json!({"id":1,"authority":"kinematic"}),
        ),
        (
            "assembly_set",
            json!({"id":1,"x":0,"y":0,"z":0,"material":"air"}),
        ),
        (
            "assembly_socket",
            json!({"id":1,"name":"port","x":0,"y":0,"z":0}),
        ),
        ("assembly_split", json!({"id":1,"at":1})),
    ] {
        assert!(try_act_scoped(&mut app, op, args).is_err(), "{op}");
    }
    act(&mut app, "assembly_transfer", request(&fresh, 500_000));
    assert!(try_act_scoped(&mut app, "assembly_transfer", request(&fresh, 499_999)).is_err());
    step(&mut app, 2);
    assert!(try_act_scoped(&mut app, "assembly_transfer", request(&fresh, 499_999)).is_err());
    let save = query(&mut app, "world.save", &json!({}));
    for path in [
        "/version",
        "/assemblies/0/tank/receipt/command/sequence",
        "/assemblies/0/tank/receipt/intake_units",
        "/assemblies/0/tank/receipt/epoch",
        "/assemblies/0/tank/receipt/accepted_tick",
        "/assemblies/0/tank/receipt/collider_generation",
        "/carriers/0/3",
        "/assemblies/0/tank/spec/capacity",
        "/assemblies/0/tank/receipt/impulse/0",
    ] {
        let mut bad = save.clone();
        *bad["state"].pointer_mut(path).unwrap() = json!(0);
        assert!(
            try_act_scoped(&mut app, "world.restore", bad).is_err(),
            "{path}"
        );
    }
    assert_eq!(query(&mut app, "world.save", &json!({})), save);
}

#[test]
fn material_loaded_beam_tips_off_actual_support_while_its_dry_control_stays_balanced() {
    let run = |load: bool| {
        let mut app = voxel_app();
        for (x1, y1, z1, x2, y2, z2, kind) in
            [(8, 0, 7, 9, 5, 12, "stone"), (5, 6, 9, 12, 6, 10, "wood")]
        {
            act(
                &mut app,
                "fill",
                json!({"x1":x1,"y1":y1,"z1":z1,"x2":x2,"y2":y2,"z2":z2,"material":kind}),
            );
        }
        act(
            &mut app,
            "tank_lift",
            json!({"x1":5,"x2":12,"y1":6,"y2":6,"z1":9,"z2":10,
            "owner":"cistern","capacity":40000000,"grams_per_unit":1,"x":7,"y":0,"z":1}),
        );
        step(&mut app, 20);
        let (entity, before) = read(&mut app, 1);
        let world = app.world_mut();
        let shape = world.get::<rp::RapierColliderHandle>(entity).unwrap().0;
        let sim = world
            .query::<&rp::RapierContextSimulation>()
            .single(world)
            .unwrap();
        let impulse: f32 = sim
            .narrow_phase
            .contact_pairs_with(shape)
            .map(|pair| pair.total_impulse_magnitude())
            .sum();
        assert!(impulse > 0., "fulcrum should carry weight before intake");
        step(&mut app, 60);
        assert!(read(&mut app, 1).1.is_sleeping());
        if load {
            let read_tank = |app: &mut App, field: &str| {
                query(app, "tank_read", &json!({"owner":"cistern","field":field}))["value"].clone()
            };
            assert_eq!(read_tank(&mut app, "ready"), 1);
            let seq = read_tank(&mut app, "sequence");
            act(
                &mut app,
                "tank_transfer",
                json!({"owner":"cistern","sequence":seq,"amount":32_000_000.0,"vx":0.,"vy":0.,"vz":0.}),
            );
            assert_eq!(read_tank(&mut app, "ready"), 0);
        }
        step(&mut app, 1);
        if load {
            let (_, moving) = read(&mut app, 1);
            assert!(!moving.is_sleeping());
            let com = moving.mass_properties().local_mprops.local_com.x;
            assert!((com - 7. / 3.).abs() < 1e-5, "COM {com}");
            let world = app.world_mut();
            let sim = world
                .query::<&rp::RapierContextSimulation>()
                .single(world)
                .unwrap();
            let mut witnesses = 0;
            for pair in sim.narrow_phase.contact_pairs_with(shape) {
                for manifold in pair.solver_manifolds() {
                    for contact in &manifold.data.solver_contacts {
                        let r = if pair.collider1 == shape {
                            contact.anchor1
                        } else {
                            contact.anchor2
                        };
                        // Fulcrum spans local x in [-1,1]. Anchors are relative to the new COM.
                        assert!((r.x + com).abs() < 1.01, "stale contact arm {r:?} at {com}");
                        witnesses += 1;
                    }
                }
            }
            eprintln!(
                "loaded COM {com}, {witnesses} fulcrum witnesses, first velocity {:?}, spin {:?}",
                moving.linvel(),
                moving.angvel()
            );
            assert!(witnesses > 0);
        }
        step(&mut app, 64);
        let (member, after) = read(&mut app, 1);
        assert_eq!(entity, member);
        assert_eq!(
            row(&mut app, 1)["tank"]["stored"],
            if load { 32_000_000 } else { 0 }
        );
        let tip = Vec3::new(3.5, 0.5, 0.5);
        let displacement = (*before.position() * tip).y - (*after.position() * tip).y;
        (displacement, after.mass())
    };
    let (dry, m) = run(false);
    let (wet, loaded) = run(true);
    assert!(dry.abs() < 0.05, "dry drop {dry}");
    assert!(wet > 0.75, "loaded drop {wet}");
    assert!((loaded - m - 32_000.).abs() < 0.01);
    eprintln!("dry beam tip drop {dry:.6} m, loaded drop {wet:.6} m, masses {m} and {loaded} kg");
}

#[test]
fn material_linked_rooms_reject_an_unqualified_tank_before_lift() {
    let save = {
        let mut ordinary = voxel_app();
        lift(&mut ordinary);
        query(&mut ordinary, "world.save", &json!({}))
    };
    let project = Project::starter("Tank and linked rooms", Mode::ThreeD);
    let loadout = super::portal::stock(&project.id);
    let (mut app, _) = super::portal::lift(project, loadout, true, None);
    assert!(
        app.world()
            .resource::<crate::doorways3::Doorways3>()
            .active()
    );
    act_scoped(
        &mut app,
        "fill",
        json!({"x1":3,"x2":4,"y1":6,"y2":6,"z1":10,"z2":10,"material":"wood"}),
    );
    let before = query(&mut app, "world.save", &json!({}));
    let outcome = try_act_scoped(
        &mut app,
        "tank_lift",
        json!({"x1":3,"x2":4,"y1":6,"y2":6,"z1":10,"z2":10,
        "owner":"cistern","capacity":50_000,"grams_per_unit":1,"x":0,"y":0,"z":0}),
    );
    assert!(outcome.is_err());
    assert_eq!(query(&mut app, "world.save", &json!({})), before);
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        plugins::scene_changed(&mut engine);
        assert!(engine.plugins.start_error.is_none());
    }
    assert_eq!(crate::mesh_installation::counts()["tick"], 0);
    act_scoped(
        &mut app,
        "fill",
        json!({"x1":3,"x2":4,"y1":6,"y2":6,"z1":10,"z2":10,"material":"wood"}),
    );
    let initial = query(&mut app, "world.save", &json!({}));
    assert!(try_act_scoped(&mut app, "world.restore", save).is_err());
    assert!(
        try_act_scoped(
            &mut app,
            "tank_lift",
            json!({"x1":3,"x2":4,"y1":6,"y2":6,"z1":10,"z2":10,
        "owner":"cistern","capacity":50_000,"grams_per_unit":1,"x":0,"y":0,"z":0})
        )
        .is_err()
    );
    assert_eq!(query(&mut app, "world.save", &json!({})), initial);
}

#[test]
fn material_new_link_between_submission_and_solve_cannot_commit() {
    use blockloom_core::tilemap::{RoomFace, RoomSpec};
    let mut app = voxel_app();
    lift(&mut app);
    let previous = row(&mut app, 1);
    let mass = read(&mut app, 1).1.mass();
    act(&mut app, "assembly_transfer", request(&previous, 500_000));
    let world = app.world_mut();
    for (id, x) in [("base", 40.), ("arm", 60.)] {
        let entity = world.spawn(Transform::from_xyz(x, 6., 10.)).id();
        world
            .non_send_mut::<Engine>()
            .entities
            .insert(id.into(), entity);
        let mut room = RoomSpec {
            size: [8.; 2],
            depth: 8.,
            ..default()
        };
        if id == "base" {
            room.doorway_3d.to = "arm".into();
            room.doorway_3d.to_face = RoomFace::Front;
        }
        world
            .resource_mut::<crate::tiles::Level>()
            .rooms
            .insert(id.into(), room);
    }
    step(&mut app, 2);
    assert!(
        app.world()
            .resource::<crate::doorways3::Doorways3>()
            .active()
    );
    let blocked = row(&mut app, 1);
    assert_eq!(blocked["tank"]["stored"], 0);
    assert_eq!(blocked["tank"]["pending"], 1);
    assert_eq!(blocked["tank"]["installed"], false);
    assert_eq!(read(&mut app, 1).1.mass(), mass);
    assert!(try_act_scoped(&mut app, "world.save", json!({})).is_err());
}

#[test]
fn material_multiple_supplies_remain_private_and_move_once_across_three_fixed_steps() {
    let mut app = voxel_app();
    for (x, owner) in [(3, "west"), (20, "east")] {
        let mut args = json!({"x1":x,"x2":x+3,"y1":9,"y2":9,"z1":8,"z2":9,
            "owner":"west","capacity":8_000_000,"grams_per_unit":1,"x":0,"y":0,"z":0});
        act(
            &mut app,
            "fill",
            json!({"x1":x,"x2":x+3,"y1":9,"y2":9,"z1":8,"z2":9,"material":"wood"}),
        );
        if owner == "east" {
            assert!(try_act_scoped(&mut app, "tank_lift", args.clone()).is_err());
            args["owner"] = json!(owner);
        }
        act(&mut app, "tank_lift", args);
    }
    step(&mut app, 3);
    let tick = row(&mut app, 1)["solver_tick"].as_u64().unwrap();
    let supplies = [(1, "west", 2_000_000), (2, "east", 3_000_000)];
    for (_, owner, amount) in supplies {
        let send = json!({"owner":owner, "sequence":1,"amount":amount,"vx":0,"vy":0,"vz":0});
        act(&mut app, "tank_transfer", send.clone());
        act(&mut app, "tank_transfer", send);
    }
    let dt = app.world().resource::<Time<Fixed>>().timestep();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(dt * 3));
    step(&mut app, 1);
    for (id, owner, amount) in supplies {
        let member = row(&mut app, id);
        assert_eq!(member["solver_tick"], tick + 3);
        assert_eq!(member["tank"]["owner"], owner);
        assert_eq!(member["tank"]["stored"], amount);
        assert_eq!(member["tank"]["receipt"]["tick"], tick);
        assert_eq!(member["tank"]["receipt"]["accepted_tick"], tick + 1);
        assert_eq!(member["tank"]["receipt"]["intake_units"], amount);
        assert!((read(&mut app, id).1.mass() - (8000. + amount as f32 / 1000.)).abs() < 0.01);
    }
    let west = row(&mut app, 1);
    act(
        &mut app,
        "assembly_split",
        json!({"id":1,"axis":"x","at":2,
        "expected":west["version"],"expected_pose":west["pose"]}),
    );
    step(&mut app, 1);
    let retained = row(&mut app, 1);
    assert_ne!(retained["incarnation"], west["incarnation"]);
    assert_eq!(retained["tank"]["installed"], true);
    assert_eq!(retained["tank"]["receipt"], west["tank"]["receipt"]);
    assert!(row(&mut app, 3).get("tank").is_none());
    let snapshot = query(&mut app, "sync.sections", &json!({}));
    let layout = snapshot["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == "members")
        .unwrap();
    let views = layout["data"]["assemblies"].as_array().unwrap();
    assert_eq!(views.len(), 3);
    assert!(views.iter().all(|view| view.get("tank").is_none()));
    assert!(try_act_scoped(&mut app, "sync.apply", snapshot).is_err());
    assert_eq!(row(&mut app, 1)["tank"], retained["tank"]);
    let saved = query(&mut app, "world.save", &json!({}));
    let dry = row(&mut app, 3);
    step(&mut app, 3);
    assert_ne!(row(&mut app, 3)["position"], dry["position"]);
    act(&mut app, "world.restore", saved);
    let rebound = row(&mut app, 3);
    assert_eq!(rebound["solver_tick"], 0);
    assert_eq!(rebound["position"], dry["position"]);
    step(&mut app, 1);
    assert_eq!(row(&mut app, 1)["tank"]["installed"], true);
}

#[test]
fn material_capability_preserves_stock_scene_restart_and_legacy_save() {
    let mut app = voxel_app();
    let spawn = |app: &mut App| {
        act(app, "set", json!({"x":3,"y":8,"z":5,"material":"wood"}));
        act(
            app,
            "assemble",
            json!({"x1":3,"x2":3,"y1":8,"y2":8,"z1":5,"z2":5,"authority":"dynamic"}),
        );
    };
    spawn(&mut app);
    step(&mut app, 4);
    let old = row(&mut app, 1);
    assert!(old["solver_tick"].as_u64().unwrap() > 0);
    assert!(old.get("tank").is_none());
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        plugins::scene_changed(&mut engine);
        assert!(engine.plugins.start_error.is_none());
    }
    assert!(
        query(&mut app, "assemblies", &json!({}))["assemblies"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    spawn(&mut app);
    let replacement = row(&mut app, 1);
    assert_ne!(replacement["version"]["epoch"], old["version"]["epoch"]);
    assert_eq!(replacement["solver_tick"], 0);
    let saved = query(&mut app, "world.save", &json!({}));
    assert_eq!(saved["state"]["version"], 3);
    assert!(saved["state"].get("carriers").is_none());
    step(&mut app, 4);
    assert!(row(&mut app, 1)["solver_tick"].as_u64().unwrap() > 0);
}

#[test]
fn material_auto_saves_after_readback_and_reopens_in_a_fresh_solver() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("voxel-tank-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join(VOXEL).join("voxel/world.json");
    let read_slot = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
    let (command, expected) = {
        let mut app = voxel_app_with_store(None, Some(&dir)).0;
        lift(&mut app);
        let initial = read_slot();
        assert_eq!(initial["version"], 12);
        let command = request(&row(&mut app, 1), 2_000_000);
        act(&mut app, "assembly_transfer", command.clone());
        assert!(try_act_scoped(&mut app, "save", json!({})).is_err());
        assert!(try_act_scoped(&mut app, "load", json!({})).is_err());
        assert!(try_act_scoped(&mut app, "world.stop", json!({})).is_err());
        assert_eq!(read_slot(), initial);
        step(&mut app, 2);
        let committed = read_slot();
        assert_eq!(
            committed["assemblies"][0]["tank"]["receipt"]["stored"],
            2_000_000
        );
        let (_, expected) = read(&mut app, 1);
        act(&mut app, "world.stop", json!({}));
        (command, expected)
    };
    let mut app = voxel_app_with_store(None, Some(&dir)).0;
    step(&mut app, 2);
    let reopened = row(&mut app, 1);
    assert_eq!(reopened["tank"]["installed"], true, "{reopened}");
    assert_eq!(reopened["tank"]["remaining"], 3_000_000);
    assert_eq!(reopened["tank"]["revision"], 2);
    let (_, actual) = read(&mut app, 1);
    assert!((expected.mass() - actual.mass()).abs() < 0.01);
    assert!(
        actual
            .mass_properties()
            .local_mprops
            .local_com
            .distance(expected.mass_properties().local_mprops.local_com)
            < 1e-5
    );
    act(&mut app, "assembly_transfer", command);
    assert!(app.world().non_send::<Engine>().plugins.meshes.is_empty());
    assert_eq!(row(&mut app, 1)["tank"]["stored"], 2_000_000);
    let old = row(&mut app, 1);
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        plugins::scene_changed(&mut engine);
        assert!(
            engine.plugins.start_error.is_none(),
            "{:?}",
            engine.plugins.start_error
        );
    }
    step(&mut app, 3);
    let changed = row(&mut app, 1);
    assert_ne!(old["version"]["epoch"], changed["version"]["epoch"]);
    assert_eq!(changed["tank"]["installed"], true);
    assert_eq!(changed["tank"]["stored"], 2_000_000);
    assert!(try_act_scoped(&mut app, "assembly_transfer", request(&old, -100_000)).is_err());
    act(&mut app, "world.stop", json!({}));
    std::fs::remove_dir_all(&dir).unwrap();
}

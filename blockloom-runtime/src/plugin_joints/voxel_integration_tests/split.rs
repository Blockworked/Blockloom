use super::*;

#[test]
fn splitting_a_tilted_mixed_material_bar_preserves_rapier_point_velocities() {
    let mut app = voxel_app();
    for (x, material) in ["wood", "stone", "wood", "stone", "stone"]
        .into_iter()
        .enumerate()
    {
        act(
            &mut app,
            "set",
            json!({"x":x, "y":1, "z":0, "material":material}),
        );
    }
    act(
        &mut app,
        "assemble",
        json!({
            "x1":0, "y1":1, "z1":0, "x2":4, "y2":1, "z2":0, "authority":"dynamic"
        }),
    );
    let mut state = query(&mut app, "world.save", &json!({}));
    let bar = &mut state["state"]["assemblies"][0];
    bar["rotation"] = json!(Quat::from_euler(EulerRot::XYZ, 0.61, -0.42, 0.89).to_array());
    bar["position"] = json!([10., 8., 10.]);
    bar["velocity"] = json!([1.25, -2.5, 0.75]);
    bar["angular_velocity"] = json!([-0.33, 1.17, 0.94]);
    act(&mut app, "world.restore", state);
    step(&mut app, 4);

    // Use the host's actual mass properties and current twist, including gravity.
    let world = app.world_mut();
    let member =
        world.resource::<PluginMeshes>().members[&(VOXEL.into(), "assembly/1".into())].entity;
    let id = world.get::<rp::RapierRigidBodyHandle>(member).unwrap().0;
    let raw = world
        .query::<&rp::RapierRigidBodySet>()
        .single(world)
        .unwrap()
        .bodies[id]
        .clone();
    assert!(raw.angvel().length() > 1.);
    act(
        &mut app,
        "assembly_split",
        json!({"id":1, "axis":"x", "at":2}),
    );

    let mut masses = Vec::new();
    let mut momentum = Vec3::ZERO;
    let mut witnessed = 0;
    for op in &app.world().non_send::<Engine>().plugins.meshes {
        let MeshOp::Put { plugin, mesh } = op else {
            continue;
        };
        if plugin != VOXEL || !matches!(mesh.name.as_str(), "assembly/1" | "assembly/2") {
            continue;
        }
        let body = mesh.body.as_ref().unwrap();
        let fragment = mesh.member.as_ref().unwrap();
        let com = fragment.center_of_mass.unwrap();
        let point = |local| {
            Vec3::from_array(mesh.origin)
                + Quat::from_array(body.rotation) * Vec3::from_array(local)
        };
        let center = point(com);
        let velocity = Vec3::from_array(body.velocity);
        let spin = Vec3::from_array(body.angular_velocity);
        assert!(raw.angvel().distance(spin) < 1e-5);
        assert!(raw.velocity_at_point(center).distance(velocity) < 1e-5);
        // Test all five material points even if a compound merged adjacent boxes.
        let cells = if mesh.name == "assembly/1" {
            0..2
        } else {
            2..5
        };
        for (i, x) in cells.enumerate() {
            let before = *raw.position() * Vec3::new(x as f32 - 2., 0.5, 0.);
            let local = Vec3::from(fragment.grid_origin) + Vec3::new(i as f32 + 0.5, 0.5, 0.5);
            let after = point(local.to_array());
            assert!(before.distance(after) < 1e-5);
            let actual = velocity + spin.cross(after - center);
            assert!(raw.velocity_at_point(before).distance(actual) < 1e-5);
            witnessed += 1;
        }
        masses.push(body.mass);
        momentum += body.mass * velocity;
    }
    assert_eq!(masses.len(), 2);
    assert_ne!(masses[0], masses[1]);
    assert_eq!(witnessed, 5);
    assert!((masses.iter().sum::<f32>() - raw.mass()).abs() < 1e-5 * raw.mass());
    assert!((momentum / raw.mass()).distance(raw.linvel()) < 1e-5);
}

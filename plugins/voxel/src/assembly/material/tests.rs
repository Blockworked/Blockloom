use super::*;
use crate::{Settings, assembly};

fn box_world() -> World {
    let mut world = World::new(&Settings {
        preset: "empty".into(),
        lighting: false,
        ticks: false,
        ..Settings::default()
    })
    .unwrap();
    world.generate("empty", 0).unwrap();
    for x in 0..4 {
        for y in 0..2 {
            for z in 0..2 {
                world.grid.set([x, y, z], 1);
            }
        }
    }
    world
}

fn spec() -> Spec {
    Spec {
        owner: "bar".into(),
        cell: [3, 1, 1],
        capacity: 5_000_000,
        grams_per_unit: 1,
    }
}

fn lift(world: &mut World, spec: Spec) -> Result<Value, Error> {
    assembly::lift(
        world,
        [0; 3],
        [3, 1, 1],
        "bar",
        Authority::Dynamic,
        Some((spec, 0)),
    )
}

#[test]
fn invalid_tank_never_takes_cells_or_ordinary_ticks() {
    let mut w = box_world();
    let before = w.checkpoint();
    for bad in [
        Spec {
            cell: [-1, 0, 0],
            ..spec()
        },
        Spec {
            cell: [4, 1, 1],
            ..spec()
        },
        Spec {
            capacity: 0,
            ..spec()
        },
        Spec {
            owner: "bad/name".into(),
            ..spec()
        },
        Spec {
            grams_per_unit: 0,
            ..spec()
        },
        Spec {
            capacity: u32::MAX,
            grams_per_unit: u32::MAX,
            ..spec()
        },
    ] {
        assert!(lift(&mut w, bad).is_err());
        assert_eq!(w.checkpoint(), before);
    }
    for id in [0, 2] {
        w.grid.set([1, 1, 1], id);
        let before = w.checkpoint();
        assert!(lift(&mut w, spec()).is_err());
        assert_eq!(w.checkpoint(), before);
    }
    w.grid.set([1, 1, 1], 1);
    w.ticks.put_back(vec![([1, 1, 1], 17)]);
    let before = w.checkpoint();
    assert!(lift(&mut w, spec()).is_err());
    assert_eq!(w.checkpoint(), before);
    assembly::assemble(&mut w, [0; 3], [3, 1, 1], "bar", Authority::Dynamic).unwrap();
    assert_eq!(w.assemblies[&1].ticks, vec![([1, 1, 1], 17)]);
    assert!(w.checkpoint().get("carriers").is_none());
}

#[test]
fn no_custody_change_or_storage_before_installation() {
    let mut w = box_world();
    let effects = lift(&mut w, spec()).unwrap();
    let order = effects["effects"].as_array().unwrap();
    let mass = order
        .iter()
        .position(|e| e["effect"] == "mesh_mass")
        .unwrap();
    assert_eq!(order[mass - 1]["name"], "assembly/1");
    assert_eq!(order[mass]["after_tick"], 0);
    assert_eq!(order[mass]["material_revision"], 1);
    assert_eq!(order[mass]["mass"], 16000.);
    assert!(can_save(&w).is_err());
    assert!(assembly::split(&mut w, 1, 0, 1, "").is_err());
    assert!(assembly::dock(&mut w, 1).is_err());
    assert_eq!(w.assemblies.len(), 1);
    let tank = w.assemblies[&1].tank.as_ref().unwrap();
    assert_eq!(tank.stored(), 0);
    assert!(tank.pending.is_none());
}

#[test]
fn observation_frame_changes_dont_change_relative_motion_or_loss() {
    let mut w = box_world();
    lift(&mut w, spec()).unwrap();
    let mut body = w.assemblies[&1].clone();
    body.velocity = [2.0, -0.5, 1.0];
    body.angular_velocity = [0.33, -1.27, 0.52];
    let incoming = [4., -3., 1.5];
    let q = 37_f32.to_radians() / 2.;
    let dry = Moments::for_load(&body, 1., 16000., &spec(), 0);
    let loaded = Moments::for_load(&body, 1., 16000., &spec(), 4_812_031);
    let original = dry.exchange(loaded, &body, 2, Some(incoming)).unwrap();
    let rotate = |[x, y, z]: [f32; 3]| {
        let (s, c) = (2. * q).sin_cos();
        [c * x - s * y, s * x + c * y, z]
    };
    let boost = |[x, y, z]: [f32; 3]| [x + 2., y - 8., z + 9.];
    body.rotation = [0., 0., q.sin(), q.cos()];
    body.position = [-27., 3., 5.];
    body.velocity = boost(rotate(body.velocity));
    body.angular_velocity = rotate(body.angular_velocity);
    let moved = dry
        .exchange(loaded, &body, 2, Some(boost(rotate(incoming))))
        .unwrap();
    let v = boost(rotate(original.mass.velocity));
    let spin = rotate(original.mass.angular_velocity);
    assert!((moved.loss - original.loss).abs() < original.loss * 1e-6);
    for i in 0..3 {
        assert!((v[i] - moved.mass.velocity[i]).abs() < 2e-6);
        assert!((spin[i] - moved.mass.angular_velocity[i]).abs() < 2e-6);
    }
    body.velocity = moved.mass.velocity;
    body.angular_velocity = moved.mass.angular_velocity;
    let drain = loaded.exchange(dry, &body, 3, None).unwrap();
    assert_eq!(drain.loss, 0.);
    for i in 0..3 {
        assert!((spin[i] - drain.mass.angular_velocity[i]).abs() < 2e-6);
    }
}

#[test]
fn reject_mechanically_indistinguishable_transfers() {
    let mut w = box_world();
    lift(&mut w, spec()).unwrap();
    let body = &w.assemblies[&1];
    let dry = Moments::for_load(body, 1., 500_000., &spec(), 0);
    let nearly = Moments::for_load(body, 1., 500_000., &spec(), 1);
    assert!(dry.exchange(nearly, body, 2, Some([1., 0., 0.])).is_err());
    // Distinct nominal f32 masses can share the inverse mass that Rapier uses.
    let one = Moments::for_load(body, 1., 16_000., &spec(), 1);
    let two = Moments::for_load(body, 1., 16_000., &spec(), 2);
    assert_ne!(one.mass as f32, two.mass as f32);
    assert!(one.exchange(two, body, 3, Some([1., 0., 0.])).is_err());
}

#[test]
fn packet_rejects_indefinite_nonphysical_and_nonfinite_moments() {
    let mut w = box_world();
    lift(&mut w, spec()).unwrap();
    let body = &w.assemblies[&1];
    let packet = Moments::for_load(body, 1., 16000., &spec(), 2_000_000).packet(body, 2);
    packet.check().unwrap();
    for inertia in [
        [1., 1., 3., 0., 0., 0.],
        [1., 1., 1., 0.4, 0.4, 0.4],
        [1., 1., 1., f32::NAN, 0., 0.],
        [1., 0., 0., 0., 0., 0.],
        [0.; 6],
    ] {
        let mut malformed = packet.clone();
        malformed.inertia = inertia;
        assert!(malformed.check().is_err(), "{malformed:?}");
    }
    let mut invalid = packet;
    invalid.material_revision = MAX_ID + 1;
    assert!(invalid.check().is_err());
}

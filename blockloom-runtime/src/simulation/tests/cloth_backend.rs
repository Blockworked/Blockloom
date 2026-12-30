//! Verify the exact Rapier integration used by a native 3D run.
use super::*;
use bevy_rapier3d::prelude as rp;

const PITCH: f32 = 0.95 / 9.;

fn sheet() -> rp::SoftBody {
    rp::SoftBody::cloth(Vec3::ZERO, Vec3::X * PITCH, -Vec3::Y * PITCH, 10, 10).map(|b| {
        b.mass(0.3)
            .particle_radius(0.005)
            .can_sleep(false)
            .self_contacts(false)
    })
}

fn scene() -> (App, Entity) {
    let mut p = Project::starter("Curtain", Mode::ThreeD);
    p.actors.clear();
    p.world.gravity = [0., -9.81, 0.];
    let mut app = headless_built(p, Mode::ThreeD, None);
    app.update();
    let context = app
        .world_mut()
        .query_filtered::<Entity, With<rp::RapierRigidBodySet>>()
        .single(app.world())
        .unwrap();
    (app, context)
}

#[test]
fn native_sheet_owns_one_surface_and_updates_its_mesh_and_moving_pins() {
    let (mut app, context) = scene();
    let start = Vec3::new(-0.475, 1., 0.);
    let body = app
        .world_mut()
        .spawn((
            Transform::from_translation(start),
            sheet(),
            rp::SoftBodyMaterial::uniform(180., 0.9),
            rp::SoftBodyPinnedParticles((0..10).map(|i| i * 10).collect()),
            rp::SoftBodyMeshSync::default(),
        ))
        .id();
    let ball = app
        .world_mut()
        .spawn((
            Transform::from_xyz(0., 0.5, -0.26),
            rp::Collider::ball(0.13),
            rp::RigidBody::KinematicPositionBased,
        ))
        .id();
    let mut impulse = 0.;
    let mut travel = 0_f32;
    let mut mesh_id = None;
    let mut prev = Vec::new();
    for step in 0..30 {
        let dz = step as f32 / 600.;
        app.world_mut()
            .get_mut::<Transform>(ball)
            .unwrap()
            .translation
            .z = -0.26 + 5. * dz;
        let pins: Vec<_> = (0..10)
            .map(|i| (i * 10, start + Vec3::new(i as f32 * PITCH, 0., dz)))
            .collect();
        app.world_mut()
            .entity_mut(body)
            .insert(rp::SoftBodyKinematicTargets(pins.clone()));
        app.update();
        let w = app.world();
        let ctx = w.entity(context);
        let set = ctx.get::<rp::RapierRigidBodySet>().unwrap();
        let shapes = ctx.get::<rp::RapierContextColliders>().unwrap();
        assert_eq!(set.soft_bodies.len(), 1);
        let sb = set.soft_body(body).unwrap();
        assert_eq!(sb.num_particles(), 100);
        let colliders = set.soft_body_colliders(&shapes.colliders, body).unwrap();
        assert_eq!(colliders.len(), 1);
        assert_eq!(shapes.colliders.len(), 2);
        let sim = ctx.get::<rp::RapierContextSimulation>().unwrap();
        impulse += sim
            .narrow_phase
            .contact_pairs_with(colliders[0])
            .map(|p| p.total_impulse_magnitude())
            .sum::<f32>();
        for (i, pin) in pins {
            let actual = sb.particle_position(i as usize);
            assert!(
                actual.distance(pin) < 0.001,
                "{step}: {actual:?} vs {pin:?}"
            );
        }
        let pose = w.get::<Transform>(body).unwrap();
        let handle = w.get::<Mesh3d>(body).unwrap();
        assert_eq!(handle.id(), *mesh_id.get_or_insert(handle.id()));
        let mesh = w.resource::<Assets<Mesh>>().get(handle.id()).unwrap();
        assert_eq!(mesh.indices().unwrap().len(), 162 * 3);
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        assert_eq!(positions.len(), 100);
        for (i, (&v, p)) in positions.iter().zip(sb.particle_positions()).enumerate() {
            assert!(p.distance(pose.transform_point(Vec3::from(v))) < 1e-5);
            assert!(sb.particle_velocity(i).is_finite());
            if !prev.is_empty() {
                assert!(p.distance(prev[i]) < 0.05);
            }
            travel = travel.max(p.z);
        }
        prev = sb.particle_positions().collect();
    }
    eprintln!("native surface max z {travel} m, normal impulse {impulse} N s");
    assert!(impulse > 1e-4 && travel > 0.08);
    for id in [body, ball] {
        app.world_mut().despawn(id);
    }
    for _ in 0..3 {
        app.update();
    }
    let ctx = app.world().entity(context);
    let set = ctx.get::<rp::RapierRigidBodySet>().unwrap();
    assert!(set.soft_bodies.is_empty() && set.bodies.is_empty());
    assert!(
        ctx.get::<rp::RapierContextColliders>()
            .unwrap()
            .colliders
            .is_empty()
    );
    assert!(
        !app.world()
            .resource::<Assets<Mesh>>()
            .contains(mesh_id.unwrap())
    );
}

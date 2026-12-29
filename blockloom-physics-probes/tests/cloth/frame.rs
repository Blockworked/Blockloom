//! A second direct binding must never contribute a second sheet of mass.
use super::*;
use rapier3d::dynamics::{SoftMeshBinding, SoftMeshFrame};

struct Scene {
    w: PhysicsWorld,
    handle: SoftBodyHandle,
    rigid: RigidBodyHandle,
    ball: ColliderHandle,
    active: ColliderHandle,
    map: Pose,
}

impl Scene {
    fn new(map: Option<Pose>) -> Self {
        let mut w = free_world();
        let handle = w.insert_soft_body(sheet().self_contacts(false));
        let s = &w.soft_bodies[handle];
        let active = if let Some(pose) = map {
            let center = *w.bodies[s.root_body()].position();
            let points = s
                .particle_positions()
                .map(|p| center.inverse_transform_point(p))
                .collect();
            let mesh = ColliderBuilder::trimesh_with_flags(
                points,
                s.boundary().to_vec(),
                rapier3d::parry::shape::TriMeshFlags::DEFORMABLE,
            )
            .unwrap();
            let h = w
                .colliders
                .insert_deformable(
                    mesh,
                    SoftMeshBinding::direct((0..s.num_particles() as u32).collect()),
                    s.root_body(),
                    &mut w.bodies,
                    &mut w.soft_bodies,
                )
                .unwrap();
            assert!(w.soft_bodies[handle].set_mesh_frame(
                h,
                Some(SoftMeshFrame {
                    pose,
                    motion: Default::default()
                })
            ));
            h
        } else {
            collider(s)
        };
        let map = map.unwrap_or(Pose::IDENTITY);
        let (rigid, ball) = w.insert(
            RigidBodyBuilder::dynamic()
                .translation(map * (aim() - Vector::Z * 0.16))
                .linvel(map.rotation * Self::velocity())
                .soft_ccd_prediction(0.04),
            ColliderBuilder::ball(0.092)
                .mass(0.18)
                .friction(0.)
                .friction_combine_rule(CoefficientCombineRule::Min),
        );
        Self {
            w,
            handle,
            rigid,
            ball,
            active,
            map,
        }
    }

    fn velocity() -> Vector {
        Vector::new(0.2, 0., 1.5)
    }

    fn step(&mut self) -> f32 {
        self.w.step();
        let s = &self.w.soft_bodies[self.handle];
        assert_eq!(self.w.soft_bodies.len(), 1);
        assert_eq!(self.w.bodies.len(), 2);
        let count = s.num_particles();
        assert_eq!(count, N * N);
        let body = &self.w.bodies[self.rigid];
        let reaction =
            (Self::velocity() - self.map.rotation.inverse() * body.linvel()) * body.mass();
        assert!(momentum(s).distance(reaction) < 1e-4);
        let mesh = s.mesh_of(self.active).unwrap();
        assert_eq!(mesh.indices(), s.boundary());
        for i in 0..count {
            assert!(
                mesh.vertex(s, i)
                    .distance(self.map * s.particle_position(i))
                    < 1e-5
            );
        }
        self.w
            .contact_pair(self.ball, self.active)
            .map_or(0., |p| p.total_impulse_magnitude())
    }
}

#[test]
fn direct_image_rows_match_one_unfolded_mass_and_impulse() {
    for event in [false, true] {
        for rotation in [
            Rotation::IDENTITY,
            Rotation::from_rotation_y(37_f32.to_radians()),
            Rotation::from_scaled_axis(Vector::new(-0.64, 0.58, 0.81)),
        ] {
            let map = Pose::from_parts(Vector::new(4., 2., -3.), rotation);
            let (mut flat, mut turn) = (Scene::new(None), Scene::new(Some(map)));
            let (mut a, mut b, mut peak) = (0., 0., 0_f32);
            if event {
                for c in [&mut flat, &mut turn] {
                    let cfg = &mut c.w.integration_parameters;
                    cfg.dt = 1. / 120.;
                    cfg.num_solver_iterations = 1;
                    cfg.num_internal_pgs_iterations = 32;
                    cfg.num_internal_stabilization_iterations = 0;
                    cfg.contact_recycling = false;
                    cfg.contact_softness.natural_frequency = 1e6;
                    cfg.static_contact_softness.natural_frequency = 1e6;
                }
            }
            for _ in 0..if event { 40 } else { 20 } {
                a += flat.step();
                b += turn.step();
                let s = &turn.w.soft_bodies[turn.handle];
                assert_eq!(s.meshes().count(), 2);
                let orig = collider(s);
                assert!(turn.w.contact_pair(turn.ball, orig).is_none());
                for (p, q) in flat.w.soft_bodies[flat.handle]
                    .particle_positions()
                    .zip(s.particle_positions())
                {
                    peak = peak.max(p.distance(q));
                }
            }
            eprintln!("direct mesh {rotation:?}: {a} vs {b} N s, peak error {peak} m");
            assert!(a > 0.01 && (a - b).abs() < 0.02 * a && peak < 0.001);
        }
    }
}

//! One material contact even when only one of two sheets uses a mapped binding.
use super::*;
use rapier3d::dynamics::SoftMeshFrame;

const H: f32 = 1. / 120.;
const LAUNCH: Vector = Vector::new(0.035, 0., 0.51);
const LIGHT: f32 = 0.081;

struct Pair {
    world: PhysicsWorld,
    handles: [SoftBodyHandle; 2],
    base: Pose,
    drift: Vector,
    mapped: Option<usize>,
}

impl Pair {
    fn new(mapped: Option<usize>, drift: Vector) -> Self {
        let mut world = free_world();
        let params = &mut world.integration_parameters;
        params.dt = H;
        params.num_solver_iterations = 1;
        params.num_internal_pgs_iterations = 32;
        params.num_internal_stabilization_iterations = 0;
        params.contact_recycling = false;
        let base = Pose::from_parts(
            Vector::new(1.4, -0.2, 1.7),
            Rotation::from_scaled_axis(Vector::new(-0.37, 0.66, 0.15)),
        );
        let handles = [0, 1].map(|i| {
            let inner = i == 1;
            let origin = if inner {
                Vector::new(0.043, -0.039, -0.042)
            } else {
                Vector::ZERO
            };
            let side = if inner { 5 } else { 6 };
            let scale = if inner { 0.097 } else { 0.1 };
            let map = if mapped == Some(i) {
                base
            } else {
                Pose::IDENTITY
            };
            let back = map.rotation.inverse();
            let handle = world.insert_soft_body(
                SoftBodyBuilder::cloth(
                    map.inverse_transform_point(origin),
                    back * Vector::X * scale,
                    back * Vector::NEG_Y * scale,
                    side,
                    side,
                )
                .mass(if inner { LIGHT } else { 0.21 })
                .self_contacts(false)
                .can_sleep(false)
                .linear_damping(0.)
                .particle_radius(SKIN),
            );
            let s = &mut world.soft_bodies[handle];
            let v = if inner { LAUNCH } else { Vector::ZERO };
            let chart = if mapped == Some(i) {
                drift
            } else {
                Vector::ZERO
            };
            for j in 0..s.num_particles() {
                s.set_particle_velocity(j, back * (v - chart));
            }
            handle
        });
        Self {
            world,
            handles,
            base,
            mapped,
            drift,
        }
    }

    fn advance(&mut self, tick: usize) -> ([Vec<Vector>; 2], [Vector; 2]) {
        let at = |t: usize| SoftMeshFrame {
            pose: Pose::from_parts(
                self.base.translation + self.drift * (H * t as f32),
                self.base.rotation,
            ),
            motion: MappedMotion {
                linear: self.drift,
                ..Default::default()
            },
        };
        if let Some(i) = self.mapped {
            let s = &mut self.world.soft_bodies[self.handles[i]];
            let h = collider(s);
            assert!(s.set_mesh_frame(h, Some(at(tick))));
            assert!(s.set_next_mesh_frame(h, at(tick + 1)));
        }
        self.world.step();
        let mut sums = [Vector::ZERO; 2];
        let points = [0, 1].map(|i| {
            let s = &self.world.soft_bodies[self.handles[i]];
            let mesh = s.meshes().next().unwrap();
            for (j, p) in s.particles().iter().enumerate() {
                sums[i] += mesh.vertex_velocity(s, j) * p.mass();
            }
            mesh.vertex_positions(s).collect()
        });
        (points, sums)
    }
}

#[test]
fn two_free_sheets_apply_each_reaction_once_in_their_particle_frames() {
    for mapped in [0, 1] {
        for drive in [Vector::ZERO, Vector::new(0.21, -0.19, 0.38)] {
            let mut control = Pair::new(None, Vector::ZERO);
            let mut trial = Pair::new(Some(mapped), drive);
            let mut peak = 0_f32;
            let mut residual = 0_f32;
            let mut impulse = [Vector::ZERO; 2];
            for tick in 0..26 {
                let (p, a) = control.advance(tick);
                let (q, b) = trial.advance(tick);
                for (u, v) in p.iter().flatten().zip(q.iter().flatten()) {
                    peak = peak.max(u.distance(*v));
                }
                impulse = [a[0], b[0]];
                for total in [a, b] {
                    residual = residual.max((total[0] + total[1]).distance(LAUNCH * LIGHT));
                }
            }
            eprintln!(
                "mapped sheet {mapped}, drift {drive}, deflection difference {peak} m, impulse {impulse:?} N s, momentum error {residual}"
            );
            assert!(impulse[0].length() > 0.001);
            assert!(peak < 0.001 && residual < 1e-5 && impulse[0].distance(impulse[1]) < 0.0002);
        }
    }
}

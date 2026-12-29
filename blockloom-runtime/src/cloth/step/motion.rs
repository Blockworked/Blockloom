//! Environmental loads and velocity coordinates for a material point in the far room.
use super::*;
use bevy_rapier3d::rapier::dynamics::{SoftBody, SoftMeshFrame};
use blockloom_core::physics::{
    doorway::PLANE_EPSILON,
    doorway3::{FrameLoad3, FrameStep3},
};

#[derive(Default)]
pub(super) struct Transport {
    step: Option<FrameStep3>,
    loads: Vec<(usize, FrameLoad3)>,
}

#[derive(Clone, Copy)]
struct Plane {
    centre: Vec3,
    normal: Vec3,
    linear: Vec3,
    angular: Vec3,
    side: Side,
}

impl Plane {
    fn at(link: portal::Binding, time: f64) -> Self {
        let pose = link.rest.sample(link.motion, time);
        let i = link.side as usize;
        let lip = pose.door.openings[i];
        Self {
            centre: lip.centre.to_array().into(),
            normal: lip.normal.to_array().into(),
            linear: pose.linear[i].to_array().into(),
            angular: pose.angular[i].to_array().into(),
            side: link.side,
        }
    }

    // At the cut, use the outgoing room for the next interval.
    fn far(self, p: Vec3, v: Vec3) -> bool {
        let r = p - self.centre;
        let d = r.dot(self.normal);
        if d.abs() > PLANE_EPSILON {
            return d > 0.;
        }
        let speed = (v - self.linear - self.angular.cross(r)).dot(self.normal);
        if speed.abs() > 1e-6 {
            speed > 0.
        } else {
            self.side == Side::B
        }
    }
}

impl Sheet {
    pub(super) fn forces(&mut self, sb: &mut SoftBody, slice: Slice) -> Result<()> {
        let Slice {
            clock,
            duration,
            gravity,
            ..
        } = slice;
        self.transport.loads.clear();
        self.transport.step = None;
        sb.reset_forces(false);
        let mut plane = None;
        let mut far = self.acceleration;
        let external = self.acceleration + gravity;
        if let Some(route) = self.route {
            let frame = route.frame(clock);
            if !sb.set_mesh_frame(route.image, Some(frame)) {
                return Err(LOST);
            }
            let link = route.binding;
            if let Some(motion) = link.motion {
                let end = route.frame(clock + f64::from(duration));
                if !sb.set_next_mesh_frame(route.image, end) {
                    return Err(LOST);
                }
                self.transport.step = Some(FrameStep3::new(
                    link.rest, motion, link.side, clock, duration,
                ));
            }
            plane = Some(Plane::at(link, clock));
            far = frame.pose.rotation.inverse() * external - gravity;
        }
        if self.transport.step.is_none() && self.acceleration == Vec3::ZERO && far == Vec3::ZERO {
            return Ok(());
        }
        for i in 0..sb.num_particles() {
            let p = &sb.particles()[i];
            if p.is_pinned() {
                continue;
            }
            let x = p.position();
            let v = p.velocity();
            let a = if !plane.is_some_and(|s| s.far(x, v)) {
                self.acceleration
            } else if let Some(step) = self.transport.step {
                let load = step.load(
                    x.to_array().into(),
                    v.to_array().into(),
                    external.to_array().into(),
                    self.damping,
                );
                self.transport.loads.push((i, load));
                Vec3::from_array(load.acceleration.to_array()) - gravity
            } else {
                far
            };
            if !a.is_finite() {
                return Err(BAD_STATE);
            }
            sb.add_particle_force(i, a * p.mass(), false);
        }
        Ok(())
    }
}

impl Tick {
    pub(crate) fn finish_trial(&self, bodies: &mut Bodies) {
        for sheet in &self.sheets {
            let Some(step) = sheet.transport.step else {
                continue;
            };
            let sb = &mut bodies.soft_bodies[sheet.handle];
            for &(i, load) in &sheet.transport.loads {
                let p = &sb.particles()[i];
                let velocity = step.velocity(
                    load,
                    p.position().to_array().into(),
                    p.velocity().to_array().into(),
                );
                sb.set_particle_velocity(i, velocity.to_array().into());
            }
        }
    }
}

fn room_velocity(map: SoftMeshFrame, p: Vec3, v: Vec3) -> Vec3 {
    map.pose.rotation * v + map.motion.velocity_at(map.pose * p)
}

impl Sheet {
    pub(super) fn measure(
        &mut self,
        elapsed: f32,
        slice: Slice,
        before: &SoftBody,
        after: &SoftBody,
        sim: &rp::RapierContextSimulation,
    ) {
        let start = self.route.map(|r| r.frame(slice.clock));
        let report = &mut self.report;
        for mesh in after.meshes() {
            let image = start.filter(|_| self.route.is_some_and(|r| r.image == mesh.collider()));
            let mut record = |impulse: Vec3, normal: f32, particles: &[u32], weights: &[f32]| {
                if normal == 0. && impulse == Vec3::ZERO {
                    return;
                }
                report.first_contact.get_or_insert(elapsed);
                report.normal_impulse += normal;
                let j = image.map_or(impulse, |f| f.pose.rotation.inverse() * impulse);
                report.surface_impulse += j;
                let (mut p, mut v) = (Vec3::ZERO, Vec3::ZERO);
                for (&i, &w) in particles.iter().zip(weights) {
                    if w != 0. {
                        let i = i as usize;
                        v += 0.5 * w * (before.particle_velocity(i) + after.particle_velocity(i));
                        p += w * before.particle_position(i);
                    }
                }
                report.contact_work += j.dot(v);
                if let Some(f) = image {
                    report.frame_work -= impulse.dot(f.motion.velocity_at(f.pose * p));
                }
            };
            for pair in sim.narrow_phase.contact_pairs_with(mesh.collider()) {
                for hit in pair.soft_contact_impulses() {
                    record(
                        hit.impulse,
                        hit.normal_impulse,
                        &hit.particles,
                        &hit.weights,
                    );
                }
                super::lining::impulses(after, mesh.collider(), pair, &mut record);
            }
        }
        for pin in after.particle_attachments() {
            let j = pin.total_particle_impulse();
            report.anchor_impulse += j;
            let i = pin.particle as usize;
            report.pin_work +=
                j.dot(0.5 * (before.particle_velocity(i) + after.particle_velocity(i)));
            if let Some(f) = pin.frame() {
                let point = f.pose * before.particle_position(i);
                report.frame_work -= (f.pose.rotation * j).dot(f.motion.velocity_at(point));
            }
        }

        let h = slice.duration;
        let end = slice.clock + f64::from(h);
        let planes = self.route.map(|r| {
            (
                Plane::at(r.binding, slice.clock),
                Plane::at(r.binding, end),
                r.frame(end),
            )
        });
        for (p, q) in before.particles().iter().zip(after.particles()) {
            let (a, b) = (p.position(), q.position());
            let (u, v) = (p.velocity(), q.velocity());
            let mut delta = b - a;
            if let (Some(f), Some((origin, finish, g))) = (start, planes) {
                let was = origin.far(a, u);
                let now = finish.far(b, v);
                if was != now {
                    report.crossings += 1;
                    if !p.is_pinned() {
                        let turned = room_velocity(g, b, v);
                        let diff = 0.5 * p.mass() * (turned.length_squared() - v.length_squared());
                        report.transport_work += if now { diff } else { -diff };
                    }
                }
                if was {
                    delta = g.pose * b - f.pose * a;
                    if !p.is_pinned() {
                        let incoming = room_velocity(f, a, u);
                        let outgoing = room_velocity(g, b, v);
                        let applied = p.mass()
                            * (outgoing * (1. + h * self.damping)
                                - incoming
                                - h * (self.acceleration + slice.gravity));
                        report.frame_work += applied.dot(f.motion.velocity_at(f.pose * a));
                    }
                }
            }
            if !p.is_pinned() {
                report.gravity_work += p.mass() * slice.gravity.dot(delta);
                report.wind_work += p.mass() * self.acceleration.dot(delta);
            }
        }
    }
}

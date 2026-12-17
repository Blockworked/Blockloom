//! Web skins are sampled at import. Simulate the named links in Rapier and
//! send only their rigid transforms back to the renderer, never vertex data.
use super::{Preview, Visual, physics::rotation};
use rapier3d::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Skin {
    names: Vec<String>,
    parents: Vec<i32>,
    bind: Vec<[f32; 3]>,
    poses: Vec<Vec<Vec<[f32; 3]>>>,
}

#[derive(Serialize)]
pub(super) struct Doll {
    pub transforms: Vec<[f32; 7]>,
    pub blend: f32,
    pub pose: Vec<(String, f32, f32)>,
    #[serde(skip)]
    links: Vec<(RigidBodyHandle, Vector)>,
    #[serde(skip)]
    root: usize,
    #[serde(skip)]
    mapping: Vec<usize>,
    #[serde(skip)]
    rotation: Rotation,
    #[serde(skip)]
    duration: f32,
    #[serde(skip)]
    height: f32,
}

impl Preview {
    pub(super) fn toggle_doll(&mut self, id: &str, limp: bool) {
        let Some(sim) = self.physics.as_mut() else {
            return;
        };
        let Some(i) = self.project.actors.iter().position(|a| a.id == id) else {
            return;
        };
        let a = &self.project.actors[i];
        let state = self.motion.get_mut(id).unwrap();
        if state.limp == limp {
            return;
        }
        if !limp {
            let Some(d) = state.doll.as_mut() else { return };
            for (h, _) in d.links.drain(..) {
                sim.world.remove_body(h);
            }
            let pos = Vector::from(a.placement().position);
            let ray = Ray::new(pos + Vector::Y * d.height, Vector::NEG_Y);
            let ground = sim
                .world
                .query_pipeline_with_filter(QueryFilter::exclude_dynamic().exclude_sensors())
                .cast_ray(&ray, d.height * 3., true);
            let lift = ground.map_or(0., |(_, t)| d.height * 1.5 - t);
            if let Some(m) = a.components.character_motor() {
                blockloom_core::physics::motor::register(id, m.clone());
            }
            self.project.actors[i].components.placement_mut().position[1] += lift;
            for t in &mut d.transforms {
                t[1] -= lift;
            }
            state.limp = false;
            state.velocity = [0.; 3];
            state.previous_position = None;
            return;
        }
        let Some(spec) = a.components.animation().and_then(|x| x.ragdoll.as_ref()) else {
            return;
        };
        let Some(Visual::Model { path, scale, .. }) = a.visual() else {
            return;
        };
        let Some(record) = self.project.plugin_resources.first() else {
            return;
        };
        let model = &record.payload[path];
        let Ok(s) = Skin::deserialize(&model["skeleton"]) else {
            return;
        };
        let n = s.names.len();
        if !(2..=96).contains(&n)
            || s.parents.len() != n
            || s.bind.len() != n
            || !(2..=32).contains(&spec.bones.len())
            || sim.world.bodies.len() + spec.bones.len() > 512
        {
            return;
        }
        let Some(chosen) = spec
            .bones
            .iter()
            .map(|name| s.names.iter().position(|x| x == name))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let ancestor = |mut j: usize| {
            for _ in 0..n {
                if let Some(k) = chosen.iter().position(|&c| c == j) {
                    return Some(k);
                }
                j = *s.parents.get(j)? as usize;
            }
            None
        };
        let parents: Vec<_> = chosen
            .iter()
            .map(|&j| ancestor(s.parents[j] as usize))
            .collect();
        let Some(root) = parents.iter().position(Option::is_none) else {
            return;
        };
        let mapping = (0..n).map(|j| ancestor(j).unwrap_or(root)).collect();
        let pose: Vec<_> = state
            .player
            .model_pose(a)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, t, w)| (name.to_string(), t, w))
            .collect();
        let mut points: Vec<Vector> = s.bind.iter().copied().map(Vector::from).collect();
        let mut total = 0.;
        for (name, time, weight) in &pose {
            let Some(k) = model["clips"]
                .as_array()
                .and_then(|clips| clips.iter().position(|c| c["name"] == *name))
            else {
                continue;
            };
            let Some(frames) = s.poses.get(k) else { return };
            if frames.len() < 2 || *weight <= 0. {
                continue;
            }
            let t = (time / model["clips"][k]["duration"].as_f64().unwrap_or(1.) as f32)
                .clamp(0., 1.)
                * (frames.len() - 1) as f32;
            let lo = (t as usize).min(frames.len() - 2);
            if frames[lo].len() != n || frames[lo + 1].len() != n {
                return;
            }
            total += weight;
            for (j, p) in points.iter_mut().enumerate() {
                let v = Vector::from(frames[lo][j]).lerp(frames[lo + 1][j].into(), t - lo as f32);
                *p = p.lerp(v, weight / total);
            }
        }
        let p = a.placement();
        let rot = rotation(p.rotation);
        let size = Vector::from(*scale) * Vector::from(p.scale3());
        for v in &mut points {
            *v = rot * (*v * size);
            if !v.is_finite() || v.length() > 1000. {
                return;
            }
        }
        sim.invalidate(i);
        let mut links = Vec::new();
        let r = spec.radius.clamp(0.005, 2.);
        for &j in &chosen {
            let base = points[j];
            let tip = s
                .parents
                .iter()
                .position(|&parent| parent == j as i32)
                .map_or(Vector::ZERO, |k| points[k] - base);
            let shape = if tip.length() > 2. * r {
                let inset = tip.normalize() * r;
                ColliderBuilder::new(SharedShape::capsule(inset, tip - inset, r))
            } else {
                ColliderBuilder::ball(r)
            };
            let (h, _) = sim.world.insert(
                RigidBodyBuilder::dynamic()
                    .translation(Vector::from(p.position) + base)
                    .linvel(Vector::from(state.travel).clamp_length_max(100.))
                    .linear_damping(0.1)
                    .angular_damping(1.)
                    .ccd_enabled(true),
                shape
                    .mass(spec.mass.clamp(0.01, 10000.) / chosen.len() as f32)
                    .user_data(i as u128),
            );
            links.push((h, base));
        }
        let limit = spec.swing.clamp(0., 180.).to_radians();
        for (k, parent) in parents.into_iter().enumerate() {
            if k == root {
                continue;
            }
            let (h, base) = links[k];
            let (up, origin) = links[parent.unwrap_or(root)];
            let mut joint = SphericalJointBuilder::new()
                .local_anchor1(base - origin)
                .contacts_enabled(false);
            for axis in [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ] {
                joint = joint.limits(axis, [-limit, limit]);
            }
            sim.world.insert_impulse_joint(up, h, joint);
        }
        state.doll = Some(Doll {
            transforms: vec![],
            blend: 1.,
            pose,
            links,
            root,
            mapping,
            rotation: rot,
            duration: spec.get_up,
            height: size.y.abs(),
        });
        state.limp = true;
    }

    pub(super) fn step_dolls(&mut self, dt: f32) {
        let sim = self.physics.as_ref().unwrap();
        for a in &mut self.project.actors {
            let state = self.motion.get_mut(&a.id).unwrap();
            let p = a.components.placement_mut();
            if let Some(old) = state.previous_position.replace(p.position) {
                state.travel =
                    ((Vector::from(p.position) - Vector::from(old)) / dt.max(1e-5)).into();
            }
            let Some(d) = state.doll.as_mut() else {
                continue;
            };
            if !state.limp {
                d.blend -= dt / d.duration.max(1e-5);
                if d.blend <= 0. {
                    state.doll = None;
                }
                continue;
            }
            let origin = sim.world.bodies[d.links[d.root].0].translation() - d.links[d.root].1;
            p.position = origin.into();
            let inv = rotation(p.rotation).inverse();
            d.transforms.clear();
            for &j in &d.mapping {
                let (h, base) = d.links[j];
                let b = &sim.world.bodies[h];
                let q = inv * b.rotation() * d.rotation;
                let t = inv * (b.translation() - origin - b.rotation() * base);
                d.transforms.push([t.x, t.y, t.z, q.x, q.y, q.z, q.w]);
            }
        }
    }
}

//! The section of every untextured 4-ball is a scaled sphere. Keep one
//! hidden unit prototype per material and send only the actual sections.
use super::{Cut, Mesh};
use crate::space::{Pose, Shape, Solid, Surface};
use glam::DVec3;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
struct Style([u32; 3], u64);

#[derive(Default)]
struct Instances {
    positions: Vec<f32>,
    scales: Vec<f32>,
}

#[derive(Default)]
pub(crate) struct Balls {
    // Present once uploaded. The flag means a visible set also exists.
    uploaded: BTreeMap<Style, bool>,
    current: BTreeMap<Style, Instances>,
}

impl Balls {
    pub(super) fn add(&mut self, color: [f32; 3], roughness: f64, cut: &Cut) {
        let set = self
            .current
            .entry(Style(color.map(f32::to_bits), roughness.to_bits()))
            .or_default();
        if let Cut::Sphere(c, r) = cut {
            set.positions.extend((*c * 0.01).as_vec3().to_array());
            set.scales.push((*r * 0.01) as f32);
        }
    }

    pub(super) fn finish(&mut self, prefix: &str, rebuild: bool, out: &mut Vec<Value>) {
        let name = |Style([r, g, b], roughness)| {
            format!("{prefix}Orb{r:08x}{g:08x}{b:08x}{roughness:016x}")
        };
        self.uploaded.retain(|&k, active| {
            if !rebuild && self.current.contains_key(&k) {
                return true;
            }
            let mesh = name(k);
            if *active {
                out.push(json!({"effect":"remove_instances","name":mesh}));
            }
            out.push(json!({"effect":"remove_mesh","name":mesh}));
            false
        });
        for (style, set) in std::mem::take(&mut self.current) {
            let mesh = name(style);
            if set.scales.is_empty() {
                if let Some(active) = self.uploaded.get_mut(&style)
                    && *active
                {
                    out.push(json!({"effect":"remove_instances","name":mesh}));
                    *active = false;
                }
                continue;
            }
            if self.uploaded.insert(style, true).is_none() {
                let mut unit = Mesh::default();
                let source = Solid {
                    pose: Pose::IDENTITY,
                    shape: Shape::Ball { radius: 100. },
                };
                unit.section(
                    source,
                    0.,
                    Cut::Sphere(DVec3::ZERO, 100.),
                    &Surface::default(),
                    style.0.map(f32::from_bits),
                );
                out.push(unit.effect(&mesh, None, f64::from_bits(style.1), false));
                out.push(json!({"effect":"mesh_visibility","name":mesh,"visible":false}));
            }
            out.push(
                json!({"effect":"instances","name":mesh,"mesh":mesh,"positions":set.positions,
                "scales":set.scales}),
            );
        }
    }
}

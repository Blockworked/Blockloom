//! A ball section is a scaled sphere. Textured instances can only share
//! geometry when the source coordinates also give them the same UV chart.
use super::{Cut, Mesh, mesh::sphere};
use crate::space::{Solid, Surface};
use blockloom_plugin_api::packed::f32s_to_string;
use glam::{DMat4, DVec3};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
struct Style([u32; 3], u64);

#[derive(Default)]
struct Instances {
    positions: Vec<f32>,
    scales: Vec<f32>,
}

impl Instances {
    fn push(&mut self, center: DVec3, radius: f64) {
        self.positions.extend((center * 0.01).as_vec3().to_array());
        self.scales.push((radius * 0.01) as f32);
    }

    fn effect(self, mesh: &str) -> Value {
        json!({"effect":"instances","name":mesh,"mesh":mesh,
            "positions":self.positions,"scales":self.scales})
    }
}

#[derive(PartialEq)]
struct Chart {
    image: String,
    tint: [f32; 3],
    surface: Surface,
    basis: DMat4,
    offset: f64,
    radius: f64,
}

impl Chart {
    fn uv(&self, n: DVec3) -> [f64; 2] {
        let local = self.basis.transpose() * (n * self.radius).extend(self.offset);
        self.surface.uv(local, None)
    }

    /// Whether only the texture coordinates can differ.
    fn same_look(&self, other: &Self) -> bool {
        self.image == other.image
            && self.tint == other.tint
            && self.surface.roughness == other.surface.roughness
    }

    fn uvs_effect(&self, mesh: &str) -> Value {
        let uvs: Vec<f32> = sphere()
            .points
            .iter()
            .flat_map(|&n| self.uv(n).map(|x| x as f32))
            .collect();
        json!({"effect":"mesh_uvs","name":mesh,"uvs":f32s_to_string(&uvs)})
    }
}

fn prototype(
    mesh: &str,
    color: [f32; 3],
    roughness: f64,
    chart: Option<&Chart>,
    out: &mut Vec<Value>,
) {
    let mut unit = Mesh::default();
    unit.sphere_geometry(DVec3::ZERO, 100., color, |n| {
        chart.map_or([0., 0.], |c| c.uv(n))
    });
    out.push(unit.effect(mesh, chart.map(|c| c.image.as_str()), roughness, false));
    out.push(json!({"effect":"mesh_visibility","name":mesh,"visible":false}));
}

#[derive(Default)]
pub(crate) struct Balls {
    // Present once uploaded. The flag means a visible set also exists.
    uploaded: BTreeMap<Style, bool>,
    current: BTreeMap<Style, Instances>,
    charts: Vec<Chart>,
    pending: Vec<(Chart, Instances)>,
}

impl Balls {
    pub(super) fn add(&mut self, color: [f32; 3], roughness: f64, cut: &Cut) {
        let set = self
            .current
            .entry(Style(color.map(f32::to_bits), roughness.to_bits()))
            .or_default();
        if let Cut::Sphere(c, r) = cut {
            set.push(*c, *r);
        }
    }

    pub(super) fn textured(
        &mut self,
        tint: [f32; 3],
        surface: &Surface,
        image: &str,
        solid: Solid,
        slice: f64,
        cut: &Cut,
    ) {
        let Cut::Sphere(center, radius) = *cut else {
            return;
        };
        let chart = Chart {
            image: image.into(),
            tint,
            surface: surface.clone(),
            basis: solid.pose.basis,
            offset: slice - solid.pose.at.w,
            radius,
        };
        if let Some((_, group)) = self.pending.iter_mut().find(|(c, _)| *c == chart) {
            group.push(center, radius);
        } else {
            let mut set = Instances::default();
            set.push(center, radius);
            self.pending.push((chart, set));
        }
    }

    pub(super) fn finish(&mut self, prefix: &str, rebuild: bool, out: &mut Vec<Value>) {
        let previous = std::mem::take(&mut self.charts);
        for (i, (chart, set)) in self.pending.drain(..).enumerate() {
            let mesh = format!("{prefix}Mapped{i}");
            let old = previous.get(i).filter(|_| !rebuild);
            if old.is_some_and(|old| *old != chart && old.same_look(&chart)) {
                out.push(chart.uvs_effect(&mesh));
            } else if old != Some(&chart) {
                prototype(
                    &mesh,
                    chart.tint,
                    chart.surface.roughness,
                    Some(&chart),
                    out,
                );
            }
            out.push(set.effect(&mesh));
            self.charts.push(chart);
        }
        for i in self.charts.len()..previous.len() {
            let mesh = format!("{prefix}Mapped{i}");
            out.push(json!({"effect":"remove_instances","name":mesh}));
            out.push(json!({"effect":"remove_mesh","name":mesh}));
        }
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
                prototype(
                    &mesh,
                    style.0.map(f32::from_bits),
                    f64::from_bits(style.1),
                    None,
                    out,
                );
            }
            out.push(set.effect(&mesh));
        }
    }
}

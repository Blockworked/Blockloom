//! Replace stable mesh slots. A moved root does not rebuild static surfaces.
use super::{Cut, Mesh};
use crate::{
    Domain,
    space::{Result, Role, Shape, Solid, Surface},
};
use glam::DVec4;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn color(hex: &str) -> [f32; 3] {
    [1, 3, 5].map(|i| {
        let srgb = u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f32 / 255.;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Layer {
    Section,
    Projection,
    Selection,
}

#[derive(PartialEq)]
struct Source {
    solid: Solid,
    offset: f64,
    tint: [f32; 3],
    surface: Surface,
}

type Style = (Layer, Option<String>, u64);

#[derive(PartialEq)]
pub(crate) struct Batch {
    style: Style,
    parts: Vec<Source>,
}

// Keep the full visual inputs, never a lossy hash or a copy of the vertex data.
#[derive(Default)]
struct Pending {
    parts: Vec<Source>,
    cuts: Vec<Cut>,
}

impl Pending {
    fn push(&mut self, source: Source, cut: Cut) {
        self.parts.push(source);
        self.cuts.push(cut);
    }
}

impl Batch {
    fn effect(&self, name: &str, cuts: Vec<Cut>) -> Value {
        let (layer, image, roughness) = &self.style;
        let mut mesh = Mesh::default();
        for (s, cut) in self.parts.iter().zip(cuts) {
            match layer {
                Layer::Section => mesh.section(s.solid, s.offset, cut, &s.surface, s.tint),
                Layer::Projection => mesh.ghost(s.solid),
                Layer::Selection => mesh.brackets(&cut),
            }
        }
        mesh.effect(
            name,
            image.as_deref(),
            f64::from_bits(*roughness),
            *layer != Layer::Section,
        )
    }
}

impl Domain {
    pub(crate) fn meshes(&mut self, fixed: bool, rebuild: bool) -> Result<Value> {
        let mut batches: [BTreeMap<Style, Pending>; 2] = Default::default();
        let scene = &self.scene;
        let mut hidden_images = BTreeSet::new();
        if rebuild {
            hidden_images.extend(scene.textures.values());
        }
        for leaf in scene.leaves()? {
            let mobile = leaf.root.role == Role::Moving;
            if !fixed && !mobile {
                continue;
            }
            let group = &mut batches[usize::from(mobile)];
            let node = leaf.node;
            let solid = scene.in_view(leaf.solid);
            let cut = solid.cut(scene.slice);
            let tint = color(&node.color);
            let texture = scene.textures.get(&node.id);
            if rebuild
                && cut.visible()
                && let Some(path) = texture
            {
                hidden_images.remove(path);
            }
            let instanced = matches!(solid.shape, Shape::Ball { .. });
            if instanced {
                let sets = &mut self.balls[usize::from(mobile)];
                if let Some(image) = texture {
                    sets.textured(tint, &node.surface, image, solid, scene.slice, &cut);
                } else {
                    sets.add(tint, node.surface.roughness, &cut);
                }
            }
            let guide = |solid, offset| Source {
                solid,
                offset,
                surface: Surface::default(),
                tint: [0.; 3],
            };
            if cut.visible() {
                if self.preview && scene.selected == node.id {
                    group
                        .entry((Layer::Selection, None, 0.8f64.to_bits()))
                        .or_default()
                        .push(guide(solid, scene.slice), solid.cut(scene.slice));
                }
                if instanced {
                    continue;
                }
                let key = (
                    Layer::Section,
                    texture.cloned(),
                    node.surface.roughness.to_bits(),
                );
                let mut source = Source {
                    solid,
                    offset: scene.slice,
                    surface: node.surface.clone(),
                    tint,
                };
                // A W-aligned extrusion has the same visible faces through
                // its depth, unless its material explicitly reads local W.
                if matches!(solid.shape, Shape::Box { .. })
                    && solid.pose.basis.w_axis.abs() == DVec4::W
                    && solid.pose.basis.row(3).abs() == DVec4::W
                    && !node.surface.plane.ends_with('W')
                {
                    source.offset = 0.;
                    source.solid.pose.at.w = 0.;
                }
                group.entry(key).or_default().push(source, cut);
            } else if scene.hints && !self.comparison {
                let mut projection = solid;
                projection.pose.at.w = 0.;
                group
                    .entry((Layer::Projection, None, 0.8f64.to_bits()))
                    .or_default()
                    .push(guide(projection, 0.), cut);
            }
        }
        let mut effects = vec![];
        if !hidden_images.is_empty() {
            effects.push(json!({"effect":"preload_tiles","textures":hidden_images}));
        }
        for (i, group) in batches.into_iter().enumerate() {
            if i == 0 && !fixed {
                continue;
            }
            let prefix = ["Room", "Mobile"][i];
            self.balls[i].finish(prefix, rebuild, &mut effects);
            let old = &self.slots[i];
            let mut next = Vec::with_capacity(group.len());
            for (j, (style, pending)) in group.into_iter().enumerate() {
                let batch = Batch {
                    style,
                    parts: pending.parts,
                };
                if rebuild || old.get(j) != Some(&batch) {
                    effects.push(batch.effect(&format!("{prefix}{j}"), pending.cuts));
                }
                next.push(batch);
            }
            for j in next.len()..old.len() {
                effects.push(json!({"effect":"remove_mesh","name":format!("{prefix}{j}")}));
            }
            self.slots[i] = next;
        }
        Ok(json!({"effects":effects}))
    }
}

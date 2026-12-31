//! Replace stable mesh slots. A moved root does not rebuild static surfaces.
use super::Mesh;
use crate::{
    Domain,
    space::{Result, Role, Shape},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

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

impl Domain {
    pub(crate) fn meshes(&mut self, fixed: bool, rebuild: bool) -> Result<Value> {
        let mut batches: [BTreeMap<_, Mesh>; 2] = Default::default();
        let scene = &self.scene;
        for leaf in scene.leaves()? {
            let mobile = leaf.root.role == Role::Moving;
            if !fixed && !mobile {
                continue;
            }
            let group = &mut batches[usize::from(mobile)];
            let node = leaf.node;
            let solid = scene.in_view(leaf.solid);
            let cut = solid.cut(scene.slice);
            let tint = if node.id == scene.selected {
                [1., 0.72, 0.12]
            } else {
                color(&node.color)
            };
            let instanced =
                matches!(solid.shape, Shape::Ball { .. }) && !scene.textures.contains_key(&node.id);
            if instanced {
                self.balls[usize::from(mobile)].add(tint, node.surface.roughness, &cut);
            }
            if cut.visible() {
                if instanced {
                    continue;
                }
                let key = (
                    false,
                    scene.textures.get(&node.id).map(String::as_str),
                    node.surface.roughness.to_bits(),
                );
                group
                    .entry(key)
                    .or_default()
                    .section(solid, scene.slice, cut, &node.surface, tint);
            } else if scene.hints && !self.comparison {
                group
                    .entry((true, None, 0.8f64.to_bits()))
                    .or_default()
                    .ghost(solid);
            }
        }
        let mut effects = vec![];
        for (i, group) in batches.into_iter().enumerate() {
            if i == 0 && !fixed {
                continue;
            }
            let prefix = ["Room", "Mobile"][i];
            self.balls[i].finish(prefix, rebuild, &mut effects);
            let count = group.len();
            for (j, ((hint, image, roughness), mesh)) in group.into_iter().enumerate() {
                effects.push(mesh.effect(
                    &format!("{prefix}{j}"),
                    image,
                    f64::from_bits(roughness),
                    hint,
                ));
            }
            for j in count..self.slots[i] {
                effects.push(json!({"effect":"remove_mesh","name":format!("{prefix}{j}")}));
            }
            self.slots[i] = count;
        }
        Ok(json!({"effects":effects}))
    }
}

//! What a graph's names mean in a scene without blocks: a material is one of
//! the terrain's layers or water, an object is one of its scatter layers, and
//! a prefab is a `.blockprefab`.

use crate::terrain::{MAX_LAYERS, ScatterLayer, ScatterShape, TerrainLayer, TerrainSpec};
use blockloom_worldgen::Matter;
use std::collections::BTreeSet;

/// What water resolves to, past every layer.
pub const WATER: Matter = MAX_LAYERS as Matter + 1;

/// Every material name a terrain answers to.
#[derive(Debug, Clone, PartialEq)]
pub struct Names {
    layers: Vec<String>,
}

pub(super) fn same(a: &str, b: &str) -> bool {
    // A cube world's `oak_leaves` and a layer called "Oak leaves" are one.
    let plain = |s: &str| {
        s.trim()
            .chars()
            .map(|c| if matches!(c, '_' | '-') { ' ' } else { c })
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    plain(a) == plain(b)
}

impl Names {
    pub fn of(spec: &TerrainSpec) -> Self {
        let named = spec.layers.iter().take(MAX_LAYERS);
        Self {
            layers: named.map(|l| l.name.clone()).collect(),
        }
    }

    pub fn resolve(&self, name: &str) -> Result<Matter, String> {
        if let Some(k) = self.layers.iter().position(|l| same(l, name)) {
            return Ok(k as Matter + 1);
        }
        if same(name, "water") {
            return Ok(WATER);
        }
        Err(format!(
            "the terrain has no layer called {name}: add one, or name one of {}",
            self.layers.join(", ")
        ))
    }

    /// The name a material goes by.
    pub fn name(&self, id: Matter) -> &str {
        match id {
            0 => "air",
            WATER => "water",
            id => self
                .layers
                .get(usize::from(id) - 1)
                .map_or("nothing", String::as_str),
        }
    }

    /// How many layers there are.
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }
}

/// The scatter layer an object's name means.
pub fn object(spec: &TerrainSpec, name: &str) -> Option<usize> {
    spec.scatter.iter().position(|l| same(&l.name, name))
}

/// A first look for a layer nobody has painted yet, from its name.
fn colour(name: &str) -> (&'static str, f32) {
    let name = name.to_lowercase();
    let is = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if is(&["snow", "ice", "frost"]) {
        ("#E9EEF2", 0.6)
    } else if is(&["sand", "beach", "dune"]) {
        ("#CDB583", 0.95)
    } else if is(&["rock", "stone", "cliff", "granite", "slate"]) {
        ("#77736C", 0.9)
    } else if is(&["dirt", "mud", "soil", "earth", "clay"]) {
        ("#6E5139", 0.95)
    } else if is(&["moss", "forest", "jungle"]) {
        ("#47602F", 0.95)
    } else if is(&["dry", "savanna", "steppe"]) {
        ("#9A8B4C", 0.95)
    } else {
        ("#5E7D3A", 0.9)
    }
}

/// Adds the layers and scatter layers `text` names and `spec` lacks, as far
/// as they fit, so a graph can be grown on a fresh Terrain. Answers what it
/// added.
pub fn adopt(spec: &mut TerrainSpec, text: &str) -> Vec<String> {
    let Ok(source) = blockloom_worldgen::source::read(text) else {
        return Vec::new();
    };
    let mut materials = Vec::new();
    let mut objects = Vec::new();
    named(&source.value, "", &mut materials, &mut objects);
    admit(spec, materials, objects)
}

/// [`adopt`] from the names themselves.
pub fn admit(spec: &mut TerrainSpec, materials: Vec<String>, objects: Vec<String>) -> Vec<String> {
    let mut added = Vec::new();
    // A Terrain nobody has touched yet carries one stock layer: it makes
    // room when the graph never asks for it.
    let fresh = spec.splat.is_empty() && spec.layers == [TerrainLayer::default()];
    if fresh && !materials.iter().any(|m| same(m, &spec.layers[0].name)) {
        spec.layers.clear();
    }
    for name in materials {
        let there = spec.layers.iter().any(|l| same(&l.name, &name));
        if there || same(&name, "water") || spec.layers.len() >= MAX_LAYERS {
            continue;
        }
        let (color, roughness) = colour(&name);
        spec.layers.push(TerrainLayer {
            name: title(&name),
            color: color.into(),
            roughness,
            ..TerrainLayer::default()
        });
        added.push(title(&name));
    }
    if spec.layers.is_empty() {
        spec.layers.push(TerrainLayer::default());
    }
    for name in objects {
        if object(spec, &name).is_some() {
            continue;
        }
        let is = |word: &str| name.to_lowercase().contains(word);
        let shape = if is("rock") || is("stone") || is("boulder") {
            ScatterShape::Rock
        } else if is("bush") || is("shrub") || is("fern") {
            ScatterShape::Bush
        } else if is("pine") || is("fir") || is("spruce") {
            ScatterShape::Pine
        } else {
            ScatterShape::Tree
        };
        spec.scatter.push(ScatterLayer {
            name: title(&name),
            color: match shape {
                ScatterShape::Rock => "#7D7A73",
                ScatterShape::Pine => "#2F5230",
                ScatterShape::Bush => "#55702F",
                ScatterShape::Tree => "#3F6B2A",
            }
            .into(),
            shape,
            // Only where the graph puts them.
            density: 0.0,
            ..ScatterLayer::default()
        });
        added.push(title(&name));
    }
    added
}

fn title(name: &str) -> String {
    let plain = name.trim().replace(['_', '-'], " ");
    let mut chars = plain.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Fields of a graph that name a material.
const MATERIAL: [&str; 9] = [
    "materials",
    "material",
    "solid",
    "empty",
    "bed",
    "block",
    "trunk",
    "leaves",
    "queue",
];

/// Every material and object name in a graph, in the order they appear.
fn named(v: &serde_json::Value, key: &str, materials: &mut Vec<String>, objects: &mut Vec<String>) {
    let mut seen: BTreeSet<String> = materials.iter().cloned().collect();
    match v {
        serde_json::Value::String(name) if MATERIAL.contains(&key) => {
            let air = same(name, "air") || same(name, "empty");
            if !air && seen.insert(name.clone()) {
                materials.push(name.clone());
            }
        }
        serde_json::Value::Array(list) => {
            for item in list {
                named(item, key, materials, objects);
            }
        }
        serde_json::Value::Object(map) => {
            if map.get("type").is_some_and(|t| t == "object")
                && let Some(name) = map.get("name").and_then(|n| n.as_str())
                && !objects.iter().any(|o| same(o, name))
            {
                objects.push(name.to_string());
            }
            for (key, item) in map {
                named(item, key, materials, objects);
            }
        }
        _ => {}
    }
}

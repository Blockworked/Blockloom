//! A terrain's ecology in the editor: what its rules say, what they grow, and
//! why one spot is full or empty. Every change is one undo step of the
//! terrain itself.

use super::{NO_PROJECT, emit, lock, store_terrain, terrain_of};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::project::Project;
use blockloom_core::terrain::TerrainSpec;
use blockloom_core::terrain::ecology::stands::{Land, problems};
use blockloom_core::terrain::ecology::survey::Around;
use blockloom_core::terrain::ecology::{EcologyEdit, Explanation, LayerRef, Stands};
use blockloom_protocol::{EditorMessage, TerrainMark};
use serde::Serialize;
use serde_json::{Value, json};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const PLAIN: &str =
    "Nothing here follows a rule yet: add one in the Ecology panel or with edit-ecology";

/// The last terrain that was grown to be looked into, and the spot picked.
#[derive(Default)]
pub(crate) struct Bench {
    grown: Option<Arc<Grown>>,
    probe: Option<Probe>,
}

/// A spot the Probe tool picked, for the Ecology panel to ask about.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Probe {
    actor: String,
    at: [f32; 2],
    serial: u64,
}

struct Grown {
    key: u64,
    actor: String,
    land: Land,
    stands: Stands,
    /// What growing it took.
    ms: f64,
}

impl Bench {
    pub(crate) fn probe(&self) -> Option<&Probe> {
        self.probe.as_ref()
    }
}

/// The scene view picked a spot.
pub(crate) fn probed(s: &mut AppState, actor: String, at: [f32; 2]) {
    let serial = s.ecology.probe.as_ref().map_or(1, |p| p.serial + 1);
    s.ecology.probe = Some(Probe { actor, at, serial });
}

/// What a terrain grows from, read under the lock and worked out after it.
struct Asked {
    actor: String,
    dir: Option<PathBuf>,
    spec: TerrainSpec,
    around: Around,
}

fn ask(s: &AppState, actor: &str) -> Result<Asked, String> {
    let spec = terrain_of(s, actor)?;
    let dir = s.project_dir().map(PathBuf::from);
    let actors = &s.project().ok_or(NO_PROJECT)?.actors;
    Ok(Asked {
        actor: actor.to_string(),
        around: Around::of(actors, actor, dir.as_deref()),
        spec,
        dir,
    })
}

impl Asked {
    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.dir.hash(&mut hasher);
        serde_json::to_string(&self.spec)
            .unwrap_or_default()
            .hash(&mut hasher);
        self.around.key().hash(&mut hasher);
        hasher.finish()
    }

    /// Grows it as the game will, from what the last look left standing.
    fn grow(self, state: &SharedState) -> Result<Arc<Grown>, String> {
        let key = self.key();
        let last = lock(state)?.ecology.grown.clone();
        if let Some(last) = last.iter().find(|g| g.key == key && g.actor == self.actor) {
            return Ok(last.clone());
        }
        let land = Land::load(self.dir.as_deref(), &self.spec, self.around);
        let began = Instant::now();
        let before = last.as_ref().filter(|g| g.actor == self.actor);
        let stands = Stands::grow(&land.site(), before.map(|g| &g.stands));
        let grown = Arc::new(Grown {
            key,
            actor: self.actor,
            stands,
            land,
            ms: began.elapsed().as_secs_f64() * 1000.0,
        });
        lock(state)?.ecology.grown = Some(grown.clone());
        Ok(grown)
    }
}

/// `ecology-report`: every layer in the order they grow, its rules in words,
/// what is wrong with them, and what they could follow.
pub(crate) fn report(state: &SharedState, actor: String) -> Result<Value, String> {
    let (asked, name) = {
        let s = lock(state)?;
        let name = s.project().and_then(|p| p.actor(&actor));
        (ask(&s, &actor)?, name.map(|a| a.name.clone()))
    };
    let spec = asked.spec.clone();
    let wrong = problems(&spec, &asked.around);
    let names = |corridor: bool| {
        let things = asked.around.things.iter();
        let mut all: Vec<String> = things
            .filter(|t| t.corridor == corridor)
            .map(|t| t.name.clone())
            .collect();
        all.sort();
        all.dedup();
        all
    };
    let (actors, corridors) = (names(false), names(true));
    let waters: Vec<_> = asked.around.waters.iter().map(|w| w.name.clone()).collect();
    let grown = spec.has_ecology().then(|| asked.grow(state)).transpose()?;
    let scatter = (0..spec.scatter.len() as u32).map(|layer| LayerRef::Scatter { layer });
    let grass = (0..spec.grass.len() as u32).map(|layer| LayerRef::Grass { layer });
    let layers: Vec<Value> = scatter
        .chain(grass)
        .map(|own| {
            let rules = spec.rules_of(own).iter().enumerate();
            let rules: Vec<Value> = rules
                .map(|(k, rule)| {
                    let found = wrong.iter().find(|(l, at, _)| (*l, *at) == (own, k));
                    json!({
                        "rule": rule,
                        "says": rule.says(),
                        "problem": found.map(|(.., why)| why),
                    })
                })
                .collect();
            let standing = match (own, &grown) {
                (LayerRef::Scatter { layer }, Some(grown)) => {
                    Some(grown.stands.instances(layer as usize).count())
                }
                _ => None,
            };
            json!({
                "layer": own,
                "name": spec.layer_name(own),
                "standing": standing,
                "rules": rules,
            })
        })
        .collect();
    let masks: Vec<Value> = spec
        .ecology
        .masks
        .iter()
        .map(|m| json!({"name": m.name, "keep_clear": m.keep_clear, "painted": !m.map.is_empty()}))
        .collect();
    Ok(json!({
        "actor": actor,
        "name": name,
        "enabled": spec.ecology.enabled,
        "wind": spec.ecology.wind,
        "masks": masks,
        "layers": layers,
        "can_follow": {
            "actors": actors,
            "corridors": corridors,
            "waters": waters,
            "paint": spec.layers.iter().map(|l| &l.name).collect::<Vec<_>>(),
        },
        "grown": grown.map(|g| json!({
            "ms": (g.ms * 10.0).round() / 10.0,
            "patches_placed": g.stands.placed,
            "patches_kept": g.stands.kept,
        })),
    }))
}

/// `explain-terrain`: why the spot of each layer nearest to a place is full
/// or empty, and the spot of the one asked about marked in the scene view.
pub(crate) fn explain(
    state: &SharedState,
    actor: String,
    at: [f32; 2],
    layer: Option<LayerRef>,
) -> Result<Vec<Explanation>, String> {
    let asked = ask(&*lock(state)?, &actor)?;
    if !asked.spec.has_ecology() {
        return Err(PLAIN.to_string());
    }
    if !asked.spec.shape().contains(at[0], at[1]) {
        let [x, z] = asked.spec.size.map(|s| s * 0.5);
        return Err(format!(
            "That is off the terrain: it runs {x} m and {z} m from its centre"
        ));
    }
    let grown = asked.grow(state)?;
    let spec = &grown.land.spec;
    let layers: Vec<LayerRef> = match layer {
        Some(layer) => vec![layer],
        None => {
            let scatter = (0..spec.scatter.len() as u32).map(|layer| LayerRef::Scatter { layer });
            let grass = (0..spec.grass.len() as u32).map(|layer| LayerRef::Grass { layer });
            scatter.chain(grass).collect()
        }
    };
    let site = grown.land.site();
    let said: Vec<Explanation> = layers
        .iter()
        .filter_map(|layer| grown.stands.explain(&site, *layer, at))
        .collect();
    if said.is_empty() {
        return Err("Nothing of that layer could grow there: give it some density".to_string());
    }
    if layer.is_some() {
        mark(&mut *lock(state)?, Some((&actor, &said[0])));
    }
    Ok(said)
}

/// Marks a spot in the scene view, or nothing.
pub(crate) fn mark(s: &mut AppState, spot: Option<(&str, &Explanation)>) {
    let mark = spot.map_or_else(TerrainMark::default, |(actor, said)| TerrainMark {
        actor: Some(actor.to_string()),
        spot: said.at,
        full: said.stands,
        to: said.steps.iter().filter_map(|step| step.to).collect(),
    });
    if let Some(runtime) = s.runtime.as_mut() {
        runtime.send(&EditorMessage::MarkTerrain(mark));
    }
}

/// `edit-ecology`: one change to a terrain's rules, masks or layer order.
pub(crate) fn edit(
    state: &SharedState,
    app: &AppHandle,
    actor: String,
    change: EcologyEdit,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.running {
        return Err("Stop the game to edit terrain".to_string());
    }
    let mut spec = terrain_of(&s, &actor)?;
    spec.edit_ecology(&change)?;
    store_terrain(&mut s, &actor, spec);
    emit(app, &mut s);
    Ok(())
}

/// Rules that follow something that isn't there, for the Problems panel.
pub(crate) fn troubles(project: &Project) -> Vec<String> {
    let mut out = Vec::new();
    for scene in &project.scenes {
        for actor in &scene.actors {
            let Some(spec) = actor.components.terrain().filter(|t| t.has_ecology()) else {
                continue;
            };
            // Names are enough here, so no model is opened.
            let around = Around::of(&scene.actors, &actor.id, None);
            out.extend(problems(spec, &around).into_iter().map(|(layer, _, why)| {
                let layer = spec.layer_name(layer);
                format!("{}: {}: {layer}: {why}", scene.name, actor.name)
            }));
        }
    }
    out
}

//! Resolved solid models for one loaded block set.

use crate::{
    grid::Block,
    registry::{BlockDef, BlockModel, Registry},
    shape::Geometry,
    solid_format::{Facing, MAX_SOLIDS, Recipe, SolidSpec},
};
use blockloom_plugin_sdk::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

pub(crate) struct Solid {
    pub recipe: Recipe,
    rotations: [Geometry; 4],
}

impl Solid {
    pub fn geometry(&self, facing: Facing) -> &Geometry {
        &self.rotations[facing.turns()]
    }
}

#[derive(Clone)]
pub struct Binding {
    pub(crate) solid: Arc<Solid>,
    spec: Arc<SolidSpec>,
    pub facing: Facing,
}

impl std::fmt::Debug for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Binding")
            .field("recipe", &self.solid.recipe)
            .field("facing", &self.facing)
            .finish()
    }
}

impl PartialEq for Binding {
    fn eq(&self, other: &Self) -> bool {
        self.facing == other.facing && self.solid.recipe == other.solid.recipe
    }
}

impl Binding {
    pub fn recipe(&self) -> &Recipe {
        &self.solid.recipe
    }

    pub(crate) fn resolve(block: &mut BlockDef) -> Result<(), String> {
        let BlockModel::Solid(model) = &mut block.model else {
            return Ok(());
        };
        if !block.collide || block.fluid.is_some() || block.embed.is_some() {
            return Err(format!(
                "Incompatible solid {}: use a colliding block without fluid or embedding",
                block.name
            ));
        }
        model.facing = model.spec.resolve_facing(&block.state)?;
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Catalog(BTreeMap<String, Arc<Solid>>);

impl Catalog {
    pub fn parse(&mut self, value: &Value) -> Result<Binding, String> {
        let spec: SolidSpec = crate::serde_json_from(value.clone()).map_err(|why| {
            format!("Invalid solid ({why}): check its ID, revision, primitive and facing")
        })?;
        let recipe = spec.recipe()?;
        let solid = if let Some(found) = self.0.get(&recipe.id) {
            if found.recipe != recipe {
                return Err(format!(
                    "Conflicting solid {}: give different geometry or revisions distinct IDs",
                    recipe.id
                ));
            }
            found.clone()
        } else {
            if self.0.len() >= MAX_SOLIDS {
                return Err(format!(
                    "Too many solids: use at most {MAX_SOLIDS} different IDs"
                ));
            }
            let rotations = crate::shape::compile_solid(&recipe.primitive)?;
            let solid = Arc::new(Solid { recipe, rotations });
            self.0.insert(spec.id.clone(), solid.clone());
            solid
        };
        Ok(Binding {
            solid,
            spec: Arc::new(spec),
            facing: Facing::default(),
        })
    }
}

impl Registry {
    pub fn has_solids(&self) -> bool {
        self.defs().any(|d| matches!(d.model, BlockModel::Solid(_)))
    }

    pub(crate) fn models(&self) -> BTreeMap<Block, Binding> {
        self.defs()
            .filter_map(|d| match &d.model {
                BlockModel::Solid(model) => Some((d.id, model.clone())),
                _ => None,
            })
            .collect()
    }

    /// Checkpoints and peers pin numeric bindings as well as canonical recipes.
    pub(crate) fn solid_dictionary(&self) -> Value {
        if !self.has_solids() {
            return Value::Null;
        }
        let mut recipes = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        for def in self.defs() {
            if let BlockModel::Solid(binding) = &def.model {
                recipes.insert(&binding.recipe().id, binding.recipe());
                bindings.insert(
                    def.id,
                    json!({"block":def.type_name,"state":def.state,
                    "solid":binding.recipe().id, "facing":binding.facing}),
                );
            }
        }
        json!({"format":1, "recipes":recipes, "bindings":bindings})
    }

    pub(crate) fn check_solids(&self, dictionary: &Value) -> Result<(), String> {
        if self.solid_dictionary() != *dictionary {
            return Err("Solid definitions or block states changed: restore the matching .blockset and .blockdef revisions".into());
        }
        Ok(())
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct State {
    block: String,
    properties: BTreeMap<String, String>,
    model: String,
}

impl State {
    fn of(def: &BlockDef) -> Self {
        let model = match &def.model {
            BlockModel::Cube => "cube".into(),
            BlockModel::Mesh { .. } => "mesh".into(),
            BlockModel::Shape(s) => s.name(),
            BlockModel::Solid(m) => format!("{} {}", m.recipe().id, m.facing.name()),
        };
        Self {
            block: def.type_name.clone(),
            properties: def.state.iter().cloned().collect(),
            model,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Dictionary {
    states: BTreeMap<Block, State>,
    solids: BTreeMap<String, Recipe>,
}

impl Registry {
    fn dictionary(&self, regions: &crate::blockworld::Regions) -> Result<Dictionary, String> {
        self.describe_palette(
            regions
                .pages
                .iter()
                .flat_map(|page| &page.runs)
                .map(|&(_, id)| (id, id)),
        )
    }

    /// World files use the original IDs. Stamps use a compact palette local to the selection.
    pub(crate) fn describe_palette(
        &self,
        entries: impl IntoIterator<Item = (Block, Block)>,
    ) -> Result<Dictionary, String> {
        let mut states = BTreeMap::new();
        let mut solids = BTreeMap::new();
        for (slot, id) in entries {
            if id == 0 || id == crate::grid::KEEP || states.contains_key(&slot) {
                continue;
            }
            let def = self.get(id).ok_or_else(|| {
                format!("Unnamed material {id}: define it in the block set before saving")
            })?;
            states.insert(slot, State::of(def));
            if let BlockModel::Solid(m) = &def.model {
                solids.insert(m.recipe().id.clone(), m.recipe().clone());
            }
        }
        Ok(Dictionary { states, solids })
    }

    pub(crate) fn identify_regions(
        &self,
        header: &mut Value,
        regions: &crate::blockworld::Regions,
    ) -> Result<(), String> {
        if self.has_solids() || regions.shapes.iter().any(|(_, s)| s == "force_cube") {
            header["registry"] = json!(self.dictionary(regions)?);
        }
        Ok(())
    }

    /// A finite world can move to another numbering when every old state still resolves.
    pub(crate) fn resolve_regions(
        &self,
        header: &Value,
        mut regions: crate::blockworld::Regions,
    ) -> Result<crate::blockworld::Regions, String> {
        let Some(record) = header.get("registry") else {
            if regions
                .pages
                .iter()
                .flat_map(|p| &p.runs)
                .any(|&(_, id)| self.is_solid_model(id))
                || regions.shapes.iter().any(|(_, s)| s == "force_cube")
            {
                return Err(
                    "Missing solid identity: re-export the world with its original block set"
                        .into(),
                );
            }
            return Ok(regions);
        };
        let saved: Dictionary = crate::serde_json_from(record.clone()).map_err(|why| {
            format!("Invalid state dictionary ({why}): restore the original .blockworld")
        })?;
        let remap = self.resolve_palette(&saved)?;
        let mut used = std::collections::BTreeSet::new();
        for (_, id) in regions.pages.iter_mut().flat_map(|p| &mut p.runs) {
            if *id != 0 && *id != crate::grid::KEEP {
                used.insert(*id);
                *id = *remap.get(id).ok_or_else(|| {
                    format!("Unknown saved material {id}: restore the original state dictionary")
                })?;
            }
        }
        if used.len() != remap.len() {
            return Err("Unused saved states: restore the original state dictionary".into());
        }
        Ok(regions)
    }

    pub(crate) fn resolve_palette(
        &self,
        saved: &Dictionary,
    ) -> Result<BTreeMap<Block, Block>, String> {
        let by_state: BTreeMap<_, _> = self
            .defs()
            .map(|d| {
                (
                    (
                        d.type_name.clone(),
                        d.state.iter().cloned().collect::<BTreeMap<_, _>>(),
                    ),
                    d,
                )
            })
            .collect();
        let mut remap = BTreeMap::new();
        let mut consumed = std::collections::BTreeSet::new();
        for (old, state) in &saved.states {
            let key = (state.block.clone(), state.properties.clone());
            let Some(def) = by_state.get(&key) else {
                return Err(format!(
                    "Cannot resolve {} {:?}: restore all saved block properties and values",
                    state.block, state.properties
                ));
            };
            if *old == 0
                || *old == crate::grid::KEEP
                || State::of(def) != *state
                || !consumed.insert(def.id)
            {
                return Err(format!(
                    "Conflicting state {}: restore its saved model and state mapping",
                    state.block
                ));
            }
            remap.insert(*old, def.id);
        }
        let live = self.describe_palette(remap.iter().map(|(&key, &id)| (key, id)))?;
        if live != *saved {
            return Err(
                "Solid geometry, revision or bindings changed: restore the matching block set"
                    .into(),
            );
        }
        Ok(remap)
    }

    pub(crate) fn is_solid_model(&self, block: Block) -> bool {
        self.get(block)
            .is_some_and(|d| matches!(d.model, BlockModel::Solid(_)))
    }

    /// Rebind the declared facing property, keeping all other state values.
    pub(crate) fn turned_solid(&self, id: Block, quarters: i32) -> Result<Block, String> {
        if quarters.rem_euclid(4) == 0 {
            return Ok(id);
        }
        let Some(def) = self.get(id) else {
            return Ok(id);
        };
        let BlockModel::Solid(binding) = &def.model else {
            return Ok(id);
        };
        let crate::Shape::Defined(facing) = crate::Shape::Defined(binding.facing).yawed(quarters)
        else {
            unreachable!()
        };
        let missing = || {
            format!(
                "{} has no {} state: dock at the original angle or define that facing",
                def.name,
                facing.name()
            )
        };
        let prop = binding.spec.facing_property.as_ref().ok_or_else(missing)?;
        let ty = self.type_of(id).ok_or_else(missing)?;
        let mut state = def.state.clone();
        state
            .iter_mut()
            .find(|(k, _)| k == prop)
            .ok_or_else(missing)?
            .1 = facing.name().to_owned();
        let turned = ty.id_for(&state).map_err(|_| missing())?;
        if !self.get(turned).is_some_and(|other| {
            matches!(&other.model, BlockModel::Solid(m)
            if m.facing == facing && m.recipe() == binding.recipe())
        }) {
            return Err(missing());
        }
        Ok(turned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Settings, World, decode_checkpoint,
        grid::{Mask, Shape},
        ray,
    };

    const CORNER: &str = include_str!("../samples/signed-dock/assets/blocks/corner.blockdef");
    const WEDGE: &str = include_str!("../samples/signed-dock/assets/blocks/wedge.blockdef");

    fn world() -> World {
        World::new(&Settings {
            min_cell: [-32., 0., 0.],
            size: [64., 16., 16.],
            preset: "empty".into(),
            blocks: vec![CORNER.into(), WEDGE.into()],
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn registry_compiles_once_and_refuses_ambiguous_or_lossy_models() {
        let w = world();
        let models = w.registry.models();
        assert_eq!(models.len(), 8);
        assert!(Arc::ptr_eq(&models[&40].solid, &models[&43].solid));
        let mut def: Value = blockloom_plugin_sdk::serde_json::from_str(CORNER).unwrap();
        for (field, value) in [
            ("id", json!("slab")),
            ("id", json!(":broken")),
            ("id", json!("My:step")),
            ("kind", json!("solid_v2")),
            ("revision", json!(0)),
            ("revision", json!(-1)),
            ("wedge", json!(true)),
            ("provider", json!("none")),
            ("facing", json!("west")),
            ("facing_property", json!("side")),
            ("boxes", json!([])),
            ("boxes", json!([[[0, 0, 0], [0.1249999999, 1, 1]]])),
            (
                "boxes",
                json!([[[0, 0, 0], [0.25, 1, 1]], [[0, 0, 0], [1, 1, 1]]]),
            ),
            ("boxes", json!([[[0, 0, 0], [0, 1, 1]]])),
            ("boxes", json!([[[0, 0, 0], [1, 1, 1.125]]])),
        ] {
            let mut bad = def.clone();
            bad["model"][field] = value;
            assert!(Registry::parse(&[bad.to_string()]).is_err(), "{bad}");
        }
        for field in ["kind", "revision", "id", "boxes"] {
            let mut bad = def.clone();
            bad["model"].as_object_mut().unwrap().remove(field);
            assert!(Registry::parse(&[bad.to_string()]).is_err(), "{bad}");
        }
        def["name"] = "other".into();
        def["id"] = 100.into();
        def["model"]["revision"] = 2.into();
        assert!(
            Registry::parse(&[CORNER.into(), def.to_string()])
                .unwrap_err()
                .contains("Conflicting solid")
        );
        let mut settings = w.settings.clone();
        settings.surface = crate::Surface::Smooth;
        assert!(World::new(&settings).is_err());
    }

    #[test]
    fn data_solids_keep_occupied_corners_and_override_intent_through_reload() {
        let mut w = world();
        let p = [-1, 1, 2];
        w.grid.set(p, 40);
        w.grid.set([0, 1, 2], 1);
        assert_eq!(w.grid.filled_fraction(p), 296. / 512.);
        assert_eq!(w.grid.shape_name(p), "dock:corner south");
        assert_eq!(w.grid.shape_override(p), None);
        let pick = |g: &crate::grid::Grid, x, z| {
            ray::cast_surface(g, [x, 3., z], [0., -1., 0.], 4.).unwrap()
        };
        assert_eq!(pick(&w.grid, -0.5, 2.5).distance, 1.75);
        assert_eq!(pick(&w.grid, -0.9, 2.5).distance, 1.);
        assert_eq!(pick(&w.grid, -0.5, 2.9).distance, 1.);
        assert_eq!(pick(&w.grid, -0.5, 2.5).placement_face, None);
        let rev = w.grid.revision();
        assert!(w.grid.reshape_named(p, "force_cube").unwrap());
        assert_eq!(w.grid.shape_at(p), Shape::Cube);
        assert_eq!(w.grid.shape_override(p).as_deref(), Some("force_cube"));
        assert_eq!(pick(&w.grid, -0.5, 2.5).distance, 1.);
        assert!(w.grid.revision() > rev);
        assert!(!w.grid.reshape_named(p, "force_cube").unwrap());
        let cp = w.checkpoint();
        assert_eq!(cp["version"], 5);
        assert_eq!(cp["solids"]["bindings"]["40"]["solid"], "dock:corner");
        let (mut g, ..) = decode_checkpoint(&w, cp.clone()).unwrap();
        assert_eq!(g.shape_at(p), Shape::Cube);
        assert_eq!(g.shape_override(p).as_deref(), Some("force_cube"));
        assert!(g.shaped_in([-1, 0, 0]).is_empty());
        assert!(g.reshape_named(p, "cube").unwrap());
        assert_eq!(g.shape_name(p), "dock:corner south");
        assert_eq!(g.shape_override(p), None);
        assert!(g.reshape_named(p, "top-slab").unwrap());
        assert_eq!(g.shape_at(p), Shape::TopSlab);
        assert!(g.reshape_named(p, "default").unwrap());
        assert_eq!(g.shape_name(p), "dock:corner south");
        let mut other = cp.clone();
        other["solids"]["recipes"]["dock:corner"]["revision"] = 99.into();
        assert!(decode_checkpoint(&w, other).is_err());
        let mut other = cp.clone();
        other["solids"]["bindings"]["40"]["facing"] = "east".into();
        assert!(decode_checkpoint(&w, other).is_err());
        let mut other = cp;
        other["version"] = 3.into();
        other.as_object_mut().unwrap().remove("solids");
        assert!(decode_checkpoint(&w, other).is_err());
    }

    #[test]
    fn carved_data_boxes_can_be_repaired_but_wedges_are_never_quantized() {
        let mut w = world();
        let p = [0, 1, 2];
        w.grid.set(p, 40);
        let mask = Mask::block([0; 3], [1; 3]);
        assert!(w.grid.carve(p, mask, None).unwrap());
        let (mut grid, ..) = decode_checkpoint(&w, w.checkpoint()).unwrap();
        assert_eq!(grid.shape_name(p), "carved");
        assert_eq!(grid.filled_fraction(p), 295. / 512.);
        assert!(grid.fill(p, mask, None).unwrap());
        assert_eq!(grid.shape_name(p), "dock:corner south");
        assert!(grid.contents(p).is_none());
        grid.set(p, 44);
        let rev = grid.revision();
        assert!(grid.carve(p, mask, None).unwrap_err().contains("analytic"));
        assert_eq!(grid.revision(), rev);
        assert_eq!(grid.shape_name(p), "dock:roof south");
    }
}

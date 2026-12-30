//! Keep retired body and joint IDs reserved when a save has no live witness.

use super::{
    BTreeMap, CHECKPOINT_VERSION_IDS, CHECKPOINT_VERSION_LEASE, CHECKPOINT_VERSION_STAMPS,
    Checkpoint, Deserialize, Error, Serialize, Value, World, assembly, fracture, serde_json_from,
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NextIds {
    assembly: u64,
    joint: u64,
    fragment: u64,
}

fn following<T>(live: &BTreeMap<u64, T>) -> u64 {
    live.keys().next_back().copied().unwrap_or(0) + 1
}

impl NextIds {
    pub(super) fn live(world: &World) -> Self {
        Self {
            assembly: world.next_assembly,
            joint: world.next_joint,
            fragment: world.next_fragment,
        }
    }

    pub(super) fn minimum(
        assemblies: &BTreeMap<u64, assembly::Assembly>,
        joints: &BTreeMap<u64, assembly::AssemblyJoint>,
        fragments: &BTreeMap<u64, fracture::Fragment>,
    ) -> Self {
        Self {
            assembly: following(assemblies),
            joint: following(joints),
            fragment: following(fragments),
        }
    }

    pub(super) fn valid(self, first: Self) -> bool {
        (first.assembly..=assembly::MAX_ID).contains(&self.assembly)
            && (first.joint..=assembly::MAX_ID).contains(&self.joint)
            && (first.fragment..=fracture::ID_LIMIT).contains(&self.fragment)
    }

    pub(super) fn retired(world: &World) -> Option<Self> {
        let ids = Self::live(world);
        (ids != Self::minimum(&world.assemblies, &world.joints, &world.fragments)).then_some(ids)
    }

    pub(super) fn install(self, world: &mut World) {
        world.next_assembly = self.assembly;
        world.next_joint = self.joint;
        world.next_fragment = self.fragment;
    }
}

pub(super) struct Restored {
    pub(super) data: Checkpoint,
    pub(super) graph: Option<std::sync::Arc<crate::graphgen::Graph>>,
    pub(super) ids: NextIds,
    pub(super) next_lease: u64,
}

impl World {
    pub(super) fn restored_graph(
        &self,
        version: u64,
        value: &Value,
    ) -> Result<Option<std::sync::Arc<crate::graphgen::Graph>>, Error> {
        let pinned = version == CHECKPOINT_VERSION_STAMPS;
        let stamps = self.graph.as_ref().filter(|graph| graph.has_stamps());
        if pinned != value.get("stamps").is_some() || pinned != stamps.is_some() {
            return Err(Error::new(
                "Stamp manifest mismatch: restore the matching graph and save",
            ));
        }
        if let Some(current) = stamps {
            let restored = current
                .with_stamps(
                    self.settings.seed,
                    &|name| self.registry.state_id(name),
                    &value["stamps"],
                    &|path, text| crate::edit::prefab_stamp(self, path, |_| Ok(text.into())),
                )
                .map_err(Error::new)?;
            let id = format!("{:016x}", restored.generator_id());
            if value["worldgen"] != id {
                return Err(Error::new(format!(
                    "Graph revision {id} does not match saved generator {}: restore the matching recipe, blocks and stamps",
                    value["worldgen"]
                )));
            }
            return Ok(Some(std::sync::Arc::new(restored)));
        }
        if value["worldgen"] != self.saved_worldgen() {
            return Err(Error::new(
                "Save uses another worldgen graph: restore the matching .blockgen, seed and blocks",
            ));
        }
        Ok(self.graph.clone())
    }

    // A checkpoint keeps autonomous drives. A pilot's drive ends with its lease.
    pub(super) fn saved_joints(&self) -> Vec<std::borrow::Cow<'_, assembly::AssemblyJoint>> {
        self.joints
            .values()
            .map(|joint| {
                if self.pilot.as_ref().is_some_and(|p| p.drives(joint.id)) {
                    let mut coast = joint.clone();
                    coast.motor.mode = assembly::JointMotorMode::Off;
                    coast.motor.target = 0.0;
                    std::borrow::Cow::Owned(coast)
                } else {
                    std::borrow::Cow::Borrowed(joint)
                }
            })
            .collect()
    }
}

impl Restored {
    pub(super) fn check(
        data: Checkpoint,
        graph: Option<std::sync::Arc<crate::graphgen::Graph>>,
        version: u64,
        value: &Value,
    ) -> Result<Self, Error> {
        let first = NextIds::minimum(&data.4, &data.5, &data.1);
        let invalid =
            || Error::new("Inconsistent voxel ID counters: restore a matching checkpoint");
        let next_lease = match (version, value.get("next_lease")) {
            (CHECKPOINT_VERSION_STAMPS, Some(n)) => n
                .as_u64()
                .filter(|n| (1..=assembly::MAX_ID).contains(n))
                .ok_or_else(invalid)?,
            (CHECKPOINT_VERSION_LEASE, Some(n)) => n
                .as_u64()
                .filter(|n| (2..=assembly::MAX_ID).contains(n))
                .ok_or_else(invalid)?,
            (CHECKPOINT_VERSION_LEASE | CHECKPOINT_VERSION_STAMPS, None) | (_, Some(_)) => {
                return Err(invalid());
            }
            (_, None) => 1,
        };
        let ids = match (version >= CHECKPOINT_VERSION_IDS, value.get("next_ids")) {
            (false, None) => first,
            (true, Some(encoded)) => {
                let ids: NextIds = serde_json_from(encoded.clone()).map_err(|_| invalid())?;
                if !ids.valid(first) || (version == CHECKPOINT_VERSION_IDS && ids == first) {
                    return Err(invalid());
                }
                ids
            }
            _ => return Err(invalid()),
        };
        Ok(Self {
            data,
            graph,
            ids,
            next_lease,
        })
    }

    pub(super) fn install(self, world: &mut World) -> Result<Vec<Value>, Error> {
        let (mut grid, fragments, seed, (ticks, entities), assemblies, joints) = self.data;
        let mut effects = world.replace_fragments(fragments)?;
        effects.extend(world.replace_assemblies(assemblies)?);
        effects.extend(world.replace_joints(joints, self.ids.joint)?);
        self.ids.install(world);
        world.next_lease = world.next_lease.max(self.next_lease);
        grid.resume_after(world.grid.revision());
        world.grid = grid;
        world.graph = self.graph;
        world.seed = seed;
        world.ticks = ticks;
        world.entities = entities;
        world.attach_blocks();
        world.attach_generator();
        world.reset_lod_meshes();
        world.sync.reset();
        world.pending.extend(&world.visible);
        world.partial.clear();
        if !world.settings.streamed {
            world.grid.mark_all_dirty();
        }
        effects.extend(world.flush());
        Ok(effects)
    }
}

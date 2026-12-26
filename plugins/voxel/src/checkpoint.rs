//! Keep retired body and joint IDs reserved when a save has no live witness.

use super::{
    BTreeMap, CHECKPOINT_VERSION_IDS, Checkpoint, Deserialize, Error, Serialize, Value, World,
    assembly, fracture, serde_json_from,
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
    pub(super) ids: NextIds,
}

impl Restored {
    pub(super) fn check(data: Checkpoint, version: u64, value: &Value) -> Result<Self, Error> {
        let first = NextIds::minimum(&data.4, &data.5, &data.1);
        let invalid =
            || Error::new("Inconsistent voxel ID counters: restore a matching checkpoint");
        let ids = match (version >= CHECKPOINT_VERSION_IDS, value.get("next_ids")) {
            (false, None) => first,
            (true, Some(encoded)) => {
                let ids: NextIds = serde_json_from(encoded.clone()).map_err(|_| invalid())?;
                if !ids.valid(first) || ids == first {
                    return Err(invalid());
                }
                ids
            }
            _ => return Err(invalid()),
        };
        Ok(Self { data, ids })
    }

    pub(super) fn install(self, world: &mut World) -> Result<Vec<Value>, Error> {
        let (mut grid, fragments, seed, (ticks, entities), assemblies, joints) = self.data;
        let mut effects = world.replace_fragments(fragments)?;
        effects.extend(world.replace_assemblies(assemblies)?);
        effects.extend(world.replace_joints(joints, self.ids.joint)?);
        self.ids.install(world);
        grid.resume_after(world.grid.revision());
        world.grid = grid;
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

//! Triangles as the pack holds them: corners on the grid, and clusters.

use crate::lattice::{Lattice, pack_way, unpack_way};
use glam::{DVec3, Vec3};
use serde::{Deserialize, Serialize};

/// Which attributes the corners of a material carry. Every cluster of one
/// material has the same ones, so it draws with one pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Has {
    pub tangent: bool,
    pub uv: bool,
    pub uv1: bool,
    pub color: bool,
}

impl Has {
    /// Bytes one corner takes on the GPU: full floats, as an ordinary model
    /// has them, so that every material and pass reads it the same.
    pub fn stride(self) -> usize {
        24 + 16 * self.tangent as usize
            + 8 * self.uv as usize
            + 8 * self.uv1 as usize
            + 16 * self.color as usize
    }
}

/// One corner with everything it carries. Corners at the same place with a
/// different normal or texture coordinate are different corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Corner {
    pub at: [i32; 3],
    pub normal: [i16; 2],
    /// The direction, then its handedness.
    pub tangent: [i16; 3],
    pub uv: [i32; 2],
    pub uv1: [i32; 2],
    pub color: [u8; 4],
}

impl Corner {
    pub fn place(&self) -> DVec3 {
        DVec3::from(self.at.map(|v| v as f64))
    }

    pub fn way(&self) -> Vec3 {
        unpack_way(self.normal)
    }

    pub fn set_way(&mut self, way: DVec3) {
        self.normal = pack_way(way);
    }
}

/// A few hundred triangles of one material.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cluster {
    pub material: u16,
    pub corners: Vec<Corner>,
    /// Three a triangle, into `corners`.
    pub indices: Vec<u16>,
}

impl Cluster {
    pub fn triangles(&self) -> impl Iterator<Item = [Corner; 3]> + '_ {
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|i| self.corners[i as usize]))
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// What it takes on the GPU.
    pub fn gpu_bytes(&self, has: Has) -> u64 {
        gpu_bytes(self.corners.len(), self.indices.len(), has)
    }

    /// The box around it, on the grid.
    pub fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let mut low = [i32::MAX; 3];
        let mut high = [i32::MIN; 3];
        for corner in &self.corners {
            for axis in 0..3 {
                low[axis] = low[axis].min(corner.at[axis]);
                high[axis] = high[axis].max(corner.at[axis]);
            }
        }
        (low, high)
    }
}

pub fn gpu_bytes(corners: usize, indices: usize, has: Has) -> u64 {
    (corners * has.stride() + (indices * 2).next_multiple_of(4)) as u64
}

/// The arrays a renderer takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrays {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub uvs1: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u16>,
}

impl Arrays {
    /// Clusters of one material in one set of arrays.
    pub fn of(clusters: &[&Cluster], has: Has, lattice: &Lattice) -> Self {
        let corners: Vec<Corner> = (clusters.iter())
            .flat_map(|cluster| cluster.corners.iter().copied())
            .collect();
        let mut first = 0;
        let mut indices = Vec::new();
        for cluster in clusters {
            indices.extend(cluster.indices.iter().map(|i| i + first));
            first += cluster.corners.len() as u16;
        }
        let pick = |yes: bool| if yes { &corners[..] } else { &[] };
        Self {
            positions: corners.iter().map(|c| lattice.point(c.at).into()).collect(),
            normals: corners.iter().map(|c| c.way().into()).collect(),
            tangents: pick(has.tangent)
                .iter()
                .map(|c| {
                    let way = unpack_way([c.tangent[0], c.tangent[1]]);
                    [
                        way.x,
                        way.y,
                        way.z,
                        if c.tangent[2] < 0 { -1.0 } else { 1.0 },
                    ]
                })
                .collect(),
            uvs: pick(has.uv).iter().map(|c| lattice.uv(c.uv)).collect(),
            uvs1: pick(has.uv1).iter().map(|c| lattice.uv(c.uv1)).collect(),
            colors: pick(has.color)
                .iter()
                .map(|c| c.color.map(|v| v as f32 / 255.0))
                .collect(),
            indices,
        }
    }
}

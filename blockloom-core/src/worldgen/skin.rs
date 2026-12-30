//! The ground of a solid as it stands in a scene, read back out of the meshes
//! it is made of, and asked what lies over a spot.

use super::Space;
use super::solid::about;
use crate::corridor::kernel::glb::Sheet;
use crate::project::Actor;
use crate::scene::Visual;
use crate::terrain::store;
use std::collections::HashMap;
use std::path::Path;

/// How wide the squares are that triangles are kept by, in metres.
const SQUARE: f32 = 4.0;

#[derive(Debug, Clone, Copy)]
struct Corner {
    at: glam::Vec3,
    colour: glam::Vec3,
}

/// Where a line straight up goes through the ground's surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    pub height: f32,
    /// Linear, 0 to 1.
    pub colour: [f32; 3],
    /// It comes out of the ground here, not into it.
    pub out: bool,
}

/// Every mesh of a generator's ground, in metres from its actor.
#[derive(Debug, Clone, Default)]
pub struct Skin {
    triangles: Vec<[Corner; 3]>,
    squares: HashMap<[i32; 2], Vec<u32>>,
}

impl Skin {
    /// The ground under `owner` among a scene's actors, its files in any of
    /// `dirs`.
    pub fn read(dirs: &[&Path], actors: &[Actor], owner: &Actor) -> Result<Self, String> {
        let space = Space::of(&owner.placement());
        let mut skin = Self::default();
        for actor in actors {
            let Some(Visual::Model { path, .. }) = actor.visual() else {
                continue;
            };
            if actor.parent() != Some(owner.id.as_str()) || store::mesh_name(path).is_none() {
                continue;
            }
            let sheet = dirs
                .iter()
                .find_map(|dir| Sheet::read(&crate::vfs::read(&dir.join(path)).ok()?))
                .ok_or_else(|| format!("The ground's mesh {path} is missing: grow it again"))?;
            let here = Space::of(&space.within(&actor.placement()));
            let corner = |v: u32| {
                let p = glam::Vec3::from(about(sheet.positions[v as usize]));
                Corner {
                    at: here.at + here.turn * (p * here.scale),
                    colour: sheet.colors[v as usize].into(),
                }
            };
            for triangle in &sheet.triangles {
                skin.add(triangle.map(corner));
            }
        }
        Ok(skin)
    }

    fn add(&mut self, corners: [Corner; 3]) {
        let n = self.triangles.len() as u32;
        let [a, b, c] = corners.map(|c| c.at);
        let square = |p: glam::Vec3| (p / SQUARE).floor().as_ivec3();
        let (lo, hi) = (square(a.min(b).min(c)), square(a.max(b).max(c)));
        for i in lo.x..=hi.x {
            for j in lo.z..=hi.z {
                self.squares.entry([i, j]).or_default().push(n);
            }
        }
        self.triangles.push(corners);
    }

    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// Every way through the surface over a spot, lowest first.
    pub fn over(&self, x: f32, z: f32) -> Vec<Crossing> {
        let square = [x, z].map(|v| (v / SQUARE).floor() as i32);
        let near = self.squares.get(&square).into_iter().flatten();
        let through = near.filter_map(|n| {
            let corners = self.triangles[*n as usize];
            let [a, b, c] = corners.map(|c| c.at);
            let area =
                |p: glam::Vec3, q: glam::Vec3| (q.x - p.x) * (z - p.z) - (q.z - p.z) * (x - p.x);
            let part = glam::vec3(area(b, c), area(c, a), area(a, b));
            if part.min_element() * part.max_element() <= 0.0 {
                return None;
            }
            let share = part / part.element_sum();
            let height = share.dot(glam::vec3(a.y, b.y, c.y));
            let colour = corners
                .iter()
                .zip(share.to_array())
                .map(|(c, share)| c.colour * share)
                .sum::<glam::Vec3>();
            Some(Crossing {
                height,
                colour: colour.to_array(),
                out: part.x < 0.0,
            })
        });
        let mut out: Vec<Crossing> = through.collect();
        out.sort_by(|a, b| a.height.total_cmp(&b.height));
        out
    }

    /// The highest ground over a spot.
    pub fn top(&self, x: f32, z: f32) -> Option<Crossing> {
        self.over(x, z).pop()
    }
}

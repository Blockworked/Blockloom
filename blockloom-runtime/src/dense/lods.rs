//! Ordinary levels of detail, to compare streaming with: five whole versions
//! of a model, all of them loaded, one of them shown. Only trials draw this
//! way. The versions come out of the same pack, so the simplifier is the same.

use super::load::{Pack, mesh_of};
use super::{Kept, view_of};
use crate::model::scene_transform;
use bevy::camera::primitives::Aabb;
use bevy::gltf::Gltf;
use bevy::prelude::*;
use blockloom_geometry::cut::Cut;
use blockloom_geometry::glam::DVec3;
use blockloom_geometry::mesh::{Arrays, Cluster};
use blockloom_geometry::pack::Head;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Of the triangles there are, how many each version keeps.
const KEPT: [f64; 5] = [1.0, 0.25, 0.0625, 0.015_625, 0.003_9];

#[derive(Component)]
pub struct WholeModel {
    actor: Entity,
    pack: PathBuf,
    look: PathBuf,
    levels: Vec<(f64, Vec<Entity>)>,
}

#[derive(Resource, Default)]
pub struct Whole {
    pub ready: bool,
    pub triangles: HashMap<AssetId<Mesh>, u64>,
}

pub fn attach(commands: &mut Commands, entity: Entity, dir: &Path, kept: &Kept, scale: [f32; 3]) {
    let folder = dir.join(blockloom_core::dense::DIR);
    let child = commands
        .spawn((
            scene_transform(scale),
            Visibility::Inherited,
            WholeModel {
                actor: entity,
                pack: folder.join(&kept.pack),
                look: folder.join(&kept.look),
                levels: Vec::new(),
            },
        ))
        .id();
    commands
        .entity(entity)
        .add_child(child)
        .insert(crate::model::ModelChild(child));
}

/// The cut of a whole model whose error is at most `error`.
fn cut_at(head: &Head, error: f64) -> Vec<u32> {
    let mut cut = Cut::coarsest(&head.graph);
    for group in (0..head.graph.groups.len() as u32).rev() {
        if head.graph.groups[group as usize].error > error {
            cut.open(&head.graph, group);
        }
    }
    cut.drawn(&head.graph)
}

pub fn build(
    mut commands: Commands,
    server: Res<AssetServer>,
    gltfs: Res<Assets<Gltf>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut whole: ResMut<Whole>,
    mut looks: Local<HashMap<Entity, Handle<Gltf>>>,
    mut models: Query<(Entity, &mut WholeModel)>,
) {
    let count = models.iter().len();
    let mut ready = 0;
    for (root, mut model) in &mut models {
        if !model.levels.is_empty() {
            ready += 1;
            continue;
        }
        let look = looks
            .entry(root)
            .or_insert_with(|| server.load(crate::worldgen::asset_path(model.look.clone())));
        if gltfs.get(&*look).is_none() || !server.is_loaded_with_dependencies(&*look) {
            continue;
        }
        let pack = match Pack::open(&model.pack) {
            Ok(pack) => pack,
            Err(why) => {
                error!("{}: {why}", model.pack.display());
                continue;
            }
        };
        let head = &pack.head;
        let pages: Vec<Vec<Cluster>> = (0..head.pages.len() as u32)
            .map(|page| pack.clusters(page).expect("a pack that was just baked"))
            .collect();
        let cluster = |id: u32| {
            let page = head.page_of(id);
            &pages[page as usize][id as usize - head.clusters_of(page).start]
        };
        let mut errors: Vec<f64> = head.graph.groups.iter().map(|g| g.error).collect();
        errors.sort_by(f64::total_cmp);
        let finest = head.triangles(cut_at(head, -1.0).into_iter());
        let (low, high) = (head.graph.clusters.iter())
            .fold((Vec3::MAX, Vec3::MIN), |(low, high), row| {
                (low.min(row.low.into()), high.max(row.high.into()))
            });
        let bounds = Aabb::from_min_max(low, high);
        for share in KEPT {
            // The smallest error that gets down to so many triangles.
            let most = (finest as f64 * share) as u64;
            let at =
                errors.partition_point(|&e| head.triangles(cut_at(head, e).into_iter()) > most);
            let error = match share {
                1.0 => -1.0,
                _ => errors[at.min(errors.len() - 1)],
            };
            let mut entities = Vec::new();
            let drawn = cut_at(head, error);
            for (n, look_row) in head.about.materials.iter().enumerate() {
                let mine: Vec<&Cluster> = (drawn.iter().map(|&id| cluster(id)))
                    .filter(|cluster| cluster.material as usize == n)
                    .collect();
                let file = look.path().cloned().expect("it was loaded from one");
                let label = format!("Material{}/std", look_row.index);
                let material: Handle<StandardMaterial> = server.load(file.with_label(label));
                let mut rest = &mine[..];
                while !rest.is_empty() {
                    let mut corners = 0;
                    let fit = rest.iter().take_while(|c| {
                        corners += c.corners.len();
                        corners <= u16::MAX as usize
                    });
                    let (now, after) = rest.split_at(fit.count());
                    rest = after;
                    let arrays = Arrays::of(now, look_row.has, &head.about.lattice);
                    let triangles = arrays.indices.len() as u64 / 3;
                    let mesh = meshes.add(mesh_of(arrays));
                    whole.triangles.insert(mesh.id(), triangles);
                    // Shown and hidden as one thing, as one mesh would be.
                    let part = (
                        Mesh3d(mesh),
                        MeshMaterial3d(material.clone()),
                        bounds,
                        Visibility::Hidden,
                        ChildOf(root),
                    );
                    entities.push(commands.spawn(part).id());
                }
            }
            let size = head.about.lattice.size();
            model.levels.push((error.max(0.0) * size, entities));
        }
        crate::model::drop_stand_in(&mut commands, model.actor);
    }
    whole.ready = count > 0 && ready == count;
}

pub fn choose(
    engine: NonSend<crate::engine::Engine>,
    detail: Res<super::Detail>,
    cameras: super::Cameras,
    models: Query<(&WholeModel, &GlobalTransform, &Children)>,
    bounds: Query<&Aabb>,
    mut seen: Query<&mut Visibility, With<Mesh3d>>,
) {
    let limits = (detail.trial).unwrap_or_else(|| engine.project.settings.detail.limits());
    let active = cameras.iter().filter(|(camera, ..)| camera.is_active);
    let views: Vec<_> = active
        .filter_map(|(c, at, lens)| view_of(c, at, lens))
        .collect();
    for (model, at, children) in &models {
        let Some(aabb) = children.iter().find_map(|child| bounds.get(child).ok()) else {
            continue;
        };
        let stand = super::stand_of(at);
        let centre = DVec3::from(aabb.center.to_array().map(f64::from));
        let ball = stand.ball(centre, f64::from(aabb.half_extents.length()));
        let fits = |error: f64| {
            let error = error as f32 * stand.stretch;
            views
                .iter()
                .all(|view| view.pixels(&ball, error) <= limits.pixels)
        };
        let pick = (1..model.levels.len())
            .rev()
            .find(|&level| fits(model.levels[level].0))
            .unwrap_or(0);
        for (level, (_, parts)) in model.levels.iter().enumerate() {
            let want = match level == pick {
                true => Visibility::Inherited,
                false => Visibility::Hidden,
            };
            for &part in parts {
                if let Ok(mut now) = seen.get_mut(part) {
                    now.set_if_neq(want);
                }
            }
        }
    }
}

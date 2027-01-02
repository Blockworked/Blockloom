//! What the editor's Detail panel asks about: how each streamed model is
//! doing, what the memory goes to, and why what is in the middle of the
//! picture isn't finer. It can also colour the pieces by any of that.

use super::load::Pack;
use super::{Cameras, DenseModel, DensePiece, Detail, Eyes, NotStreamed, Paint as Laid, Swatch};
use super::{lay, stand_of, view_of, want};
use crate::engine::{ActorId, Engine};
use bevy::prelude::*;
use blockloom_core::dense::view::{ERRORS, LEVELS, Middle, Ordinary, Paint, Report, Seen, WHYS};
use blockloom_geometry::budget::{Coarse, MOST_PIXELS, ModelKey};
use blockloom_geometry::cut::NONE;
use blockloom_geometry::glam;
use blockloom_geometry::screen::{Stand, View};
use blockloom_protocol::RuntimeMessage;
use std::collections::HashMap;
use std::time::Duration;

/// Clusters looked into for what is in the middle, nearest first.
const TRIED: usize = 48;

pub fn register(app: &mut App) {
    app.init_resource::<Colours>()
        .add_systems(Last, tell.run_if(crate::is_3d));
}

pub fn painting(engine: &Engine) -> bool {
    engine.detail_watch.on && engine.detail_watch.paint != Paint::Off
}

/// Tells the editor, twice a second.
#[allow(clippy::type_complexity)]
fn tell(
    time: Res<Time<Real>>,
    mut next: Local<Duration>,
    engine: NonSend<Engine>,
    detail: Res<Detail>,
    models: Query<(&DenseModel, &GlobalTransform)>,
    ordinary: Query<(&ActorId, &NotStreamed)>,
    cameras: Cameras,
) {
    if !engine.detail_watch.on || time.elapsed() < *next {
        return;
    }
    *next = time.elapsed() + Duration::from_millis(500);
    let source = |id: &str| match engine.actor(id).and_then(|a| a.visual()) {
        Some(blockloom_core::scene::Visual::Model { path, .. }) => path.clone(),
        _ => String::new(),
    };
    let keeper = &detail.keeper;
    let (reading, queued) = keeper.waiting();
    let report = Report {
        models: models
            .iter()
            .map(|(model, _)| seen(&detail, model))
            .collect(),
        ordinary: (ordinary.iter())
            .map(|(id, why)| Ordinary {
                actor: id.0.clone(),
                source: source(&id.0),
                why: why.0.clone(),
            })
            .collect(),
        limits: *keeper.limits(),
        ledger: keeper.ledger(),
        totals: keeper.totals(),
        held: detail.held,
        most_held: detail.most_held,
        whole: detail.whole(),
        choosing: detail.took.as_secs_f32() * 1e3,
        longest: detail.longest.as_secs_f32() * 1e3,
        reading,
        queued,
        middle: (cameras.iter().filter(|(camera, ..)| camera.is_active))
            .filter_map(|(camera, at, lens)| view_of(camera, at, lens))
            .find_map(|view| middle(&detail, &models, &view)),
        adapter: detail.adapter.clone(),
    };
    crate::bridge::send(&RuntimeMessage::Detail(Box::new(report)));
}

fn seen(detail: &Detail, model: &DenseModel) -> Seen {
    let pack = model
        .drawn
        .as_ref()
        .and_then(|d| detail.open(d.pack)?.pack.clone());
    let triangles = match (&pack, &model.drawn) {
        (Some(pack), Some(drawn)) => (drawn.pieces.keys())
            .map(|&(page, n)| {
                let clusters = &pack.head.pieces(page)[n as usize].clusters;
                pack.head.triangles(clusters.iter().copied())
            })
            .sum(),
        _ => 0,
    };
    Seen {
        actor: model.id.clone(),
        source: model.source.clone(),
        triangles,
        finest: model.kept.triangles,
        standing: (model.key).map_or_else(Default::default, |key| detail.keeper.standing(key)),
        behind: model.behind.as_ref().map(ToString::to_string),
        starting: model.drawn.is_none(),
    }
}

/// The triangle in the middle of the picture, and the cluster it is in.
fn middle(
    detail: &Detail,
    models: &Query<(&DenseModel, &GlobalTransform)>,
    view: &View,
) -> Option<Middle> {
    // Every cluster the line of sight goes through the box of.
    let mut boxes = Vec::new();
    for (model, at) in models {
        let (Some(drawn), Some(key)) = (&model.drawn, model.key) else {
            continue;
        };
        let Some(pack) = detail.open(drawn.pack).and_then(|open| open.pack.as_ref()) else {
            continue;
        };
        // In the model's own units, where a step along the line is still one
        // of the world's.
        let back = glam::Affine3A::from_cols_array(&at.affine().inverse().to_cols_array());
        let eye = back.transform_point3(view.eye);
        let way = back.transform_vector3(view.forward);
        for &(page, n) in drawn.pieces.keys() {
            for &cluster in &pack.head.pieces(page)[n as usize].clusters {
                let row = &pack.head.graph.clusters[cluster as usize];
                if let Some(near) = enters(eye, way, row.low.into(), row.high.into()) {
                    boxes.push((near, model, key, pack, at, page, cluster, eye, way));
                }
            }
        }
    }
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut pages: HashMap<(ModelKey, u32), Vec<blockloom_geometry::mesh::Cluster>> =
        HashMap::new();
    let mut best: Option<(f32, usize, glam::Vec3)> = None;
    for (n, (near, _, key, pack, _, page, cluster, eye, way)) in
        boxes.iter().enumerate().take(TRIED)
    {
        if best.is_some_and(|(far, ..)| far < *near) {
            break;
        }
        let clusters = pages
            .entry((*key, *page))
            .or_insert_with(|| pack.clusters(*page).unwrap_or_default());
        let first = pack.head.clusters_of(*page).start as u32;
        let Some(shape) = clusters.get((cluster - first) as usize) else {
            continue;
        };
        let lattice = &pack.head.about.lattice;
        for corners in shape.triangles() {
            let corners = corners.map(|corner| lattice.point(corner.at));
            if let Some(far) = crosses(*eye, *way, corners)
                && best.is_none_or(|(best, ..)| far < best)
            {
                let out = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
                best = Some((far, n, out.normalize_or_zero()));
            }
        }
    }
    let (away, n, out) = best?;
    let (_, model, key, pack, at, _, cluster, eye, way) = boxes[n];
    let row = &pack.head.graph.clusters[cluster as usize];
    let eyes = Eyes {
        views: vec![*view],
        suns: Vec::new(),
    };
    let (error, pixels) = off(pack, cluster, &stand_of(at), &eyes);
    let level = pack.level(cluster);
    Some(Middle {
        actor: model.id.clone(),
        source: model.source.clone(),
        level,
        levels: pack.levels.iter().copied().max().unwrap_or(0).into(),
        error,
        pixels,
        away,
        why: detail.keeper.why(key, cluster).unwrap_or(Coarse::Loading),
        triangles: row.indices / 3,
        finer_bytes: match row.maker {
            NONE => 0,
            maker => pack.head.gpu_bytes(maker + 1),
        },
        material: pack.head.about.materials[row.material as usize]
            .name
            .clone(),
        spot: (eye + way * away).to_array(),
        out: out.to_array(),
    })
}

/// How far a cluster can be from the real surface: in the world, and on the
/// screen.
fn off(pack: &Pack, cluster: u32, stand: &Stand, eyes: &Eyes) -> (f32, f32) {
    let maker = pack.head.graph.clusters[cluster as usize].maker;
    let step = pack.head.about.lattice.size();
    match maker {
        NONE => (
            pack.head.about.lattice.rounding() as f32 * stand.stretch,
            0.0,
        ),
        maker => {
            let row = &pack.head.graph.groups[maker as usize];
            let error = (row.error * step) as f32 * stand.stretch;
            let pixels = want(&pack.head, maker, stand, eyes).pixels;
            (error, pixels.min(MOST_PIXELS))
        }
    }
}

/// Where a line goes into a box, if it does.
fn enters(eye: glam::Vec3, way: glam::Vec3, low: glam::Vec3, high: glam::Vec3) -> Option<f32> {
    let (a, b) = ((low - eye) / way, (high - eye) / way);
    let near = a.min(b).max_element().max(0.0);
    (near <= a.max(b).min_element()).then_some(near)
}

/// Where a line crosses a triangle.
fn crosses(eye: glam::Vec3, way: glam::Vec3, [a, b, c]: [glam::Vec3; 3]) -> Option<f32> {
    let (u, v) = (b - a, c - a);
    let p = way.cross(v);
    let size = u.dot(p);
    if size == 0.0 {
        return None;
    }
    let from = eye - a;
    let s = from.dot(p) / size;
    let q = from.cross(u);
    let t = way.dot(q) / size;
    let far = v.dot(q) / size;
    (s >= 0.0 && t >= 0.0 && s + t <= 1.0 && far > 0.0).then_some(far)
}

// --- Colours ------------------------------------------------------------------

#[derive(Resource, Default)]
pub struct Colours {
    plain: HashMap<&'static str, Handle<StandardMaterial>>,
    worn: HashMap<Entity, &'static str>,
}

/// Colours the pieces, or gives them their own materials back.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    mut commands: Commands,
    mut colours: ResMut<Colours>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    engine: NonSend<Engine>,
    detail: Res<Detail>,
    models: Query<(&DenseModel, &GlobalTransform)>,
    pieces: Query<(Entity, &DensePiece)>,
    swatches: Query<Laid, With<Swatch>>,
) {
    let colours = &mut *colours;
    if !painting(&engine) {
        if colours.worn.is_empty() {
            return;
        }
        for (entity, piece) in &pieces {
            let swatch = (models.get(piece.model).ok())
                .and_then(|(model, _)| model.drawn.as_ref()?.swatches.get(piece.material as usize));
            if let Some(laid) = swatch.and_then(|&swatch| swatches.get(swatch).ok()) {
                lay(&mut commands.entity(entity), laid);
            }
        }
        colours.worn.clear();
        return;
    }
    let limit = detail.keeper.limits().pixels;
    let mut worn = HashMap::with_capacity(colours.worn.len());
    for (entity, piece) in &pieces {
        let Ok((model, at)) = models.get(piece.model) else {
            continue;
        };
        let pack = model
            .drawn
            .as_ref()
            .and_then(|d| detail.open(d.pack)?.pack.as_ref());
        let (Some(pack), Some(key)) = (pack, model.key) else {
            continue;
        };
        let colour = match engine.detail_watch.paint {
            Paint::Off => continue,
            Paint::Level => LEVELS[(pack.level(piece.cluster) as usize).min(LEVELS.len() - 1)],
            Paint::Error => {
                let share = off(pack, piece.cluster, &stand_of(at), &detail.eyes).1 / limit;
                let step = ERRORS.iter().find(|(most, _)| share <= *most);
                step.unwrap_or(&ERRORS[ERRORS.len() - 1]).1
            }
            Paint::Why => {
                let why = detail
                    .keeper
                    .why(key, piece.cluster)
                    .unwrap_or(Coarse::Loading);
                WHYS.iter().find(|(w, _)| *w == why).unwrap_or(&WHYS[0]).1
            }
        };
        worn.insert(entity, colour);
        if colours.worn.get(&entity) == Some(&colour) {
            continue;
        }
        let handle = colours.plain.entry(colour).or_insert_with(|| {
            materials.add(StandardMaterial {
                base_color: crate::world::parse_color(colour),
                perceptual_roughness: 0.9,
                ..default()
            })
        });
        lay(
            &mut commands.entity(entity),
            (Some(&MeshMaterial3d(handle.clone())), None),
        );
    }
    colours.worn = worn;
}

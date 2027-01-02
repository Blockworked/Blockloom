//! The engine's experimental meshlets, on the same models and along the same
//! track as the other ways. Only for finding out on a given card what they
//! would gain: they hold every model whole, and a card without what they need
//! would end the process, so [`missing`] asks first. Needs the `meshlet-trial`
//! feature.

use bevy::pbr::experimental::meshlet::{
    MESHLET_DEFAULT_VERTEX_POSITION_QUANTIZATION_FACTOR, MeshletMesh, MeshletMesh3d, MeshletPlugin,
};
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapter;
use std::collections::HashMap;

/// Room for clusters on show at once, far under what the plugin takes.
const SLOTS: u32 = 1 << 19;

/// What this card lacks for meshlets, if anything.
pub fn missing(adapter: &RenderAdapter) -> Option<String> {
    let lacks = MeshletPlugin::required_wgpu_features().difference(adapter.features());
    (!lacks.is_empty()).then(|| format!("{lacks:?}"))
}

pub fn register(app: &mut App) {
    app.add_plugins(MeshletPlugin {
        cluster_buffer_slots: SLOTS,
    })
    .init_resource::<Made>()
    .add_systems(Update, swap)
    // After whatever sets a camera's quality.
    .add_systems(Last, no_samples);
}

/// Meshlets can't be drawn with several samples a pixel.
fn no_samples(mut cameras: Query<&mut Msaa>) {
    for mut msaa in &mut cameras {
        msaa.set_if_neq(Msaa::Off);
    }
}

/// Meshes made into meshlets, and whether all of them are.
#[derive(Resource, Default)]
pub struct Made {
    of: HashMap<AssetId<Mesh>, Option<Handle<MeshletMesh>>>,
    pub ready: bool,
}

fn swap(
    mut commands: Commands,
    mut made: ResMut<Made>,
    meshes: Res<Assets<Mesh>>,
    mut meshlets: ResMut<Assets<MeshletMesh>>,
    scenes: Query<(Entity, Has<crate::model::RestPose>), With<crate::model::ModelScene>>,
    children: Query<&Children>,
    parts: Query<&Mesh3d, With<MeshMaterial3d<StandardMaterial>>>,
) {
    if made.ready || scenes.is_empty() || scenes.iter().any(|(_, ready)| !ready) {
        return;
    }
    for (scene, _) in &scenes {
        for part in children.iter_descendants(scene) {
            let Ok(mesh) = parts.get(part) else { continue };
            let made = made.of.entry(mesh.id()).or_insert_with(|| {
                let start = bevy::platform::time::Instant::now();
                let whole = meshes.get(&mesh.0).expect("a loaded scene has its meshes");
                let factor = MESHLET_DEFAULT_VERTEX_POSITION_QUANTIZATION_FACTOR;
                let whole = plain(whole);
                // The engine's builder stops the program when its own checks
                // fail, as they do on some models. Those are drawn whole.
                let made = std::panic::catch_unwind(|| MeshletMesh::from_mesh(&whole, factor));
                let Ok(Ok(out)) = made else {
                    eprintln!("The engine couldn't make meshlets of a model: it is drawn whole");
                    return None;
                };
                println!("Made meshlets in {:.1} s", start.elapsed().as_secs_f32());
                Some(meshlets.add(out))
            });
            let Some(made) = made else { continue };
            commands
                .entity(part)
                .remove::<Mesh3d>()
                .insert(MeshletMesh3d(made.clone()));
        }
    }
    made.ready = true;
}

/// The attributes meshlets take, and no others.
fn plain(mesh: &Mesh) -> Mesh {
    use bevy::mesh::{Indices, PrimitiveTopology};
    let mut out = Mesh::new(PrimitiveTopology::TriangleList, mesh.asset_usage);
    for attribute in [
        Mesh::ATTRIBUTE_POSITION,
        Mesh::ATTRIBUTE_NORMAL,
        Mesh::ATTRIBUTE_UV_0,
    ] {
        if let Some(values) = mesh.attribute(attribute) {
            out.insert_attribute(attribute, values.clone());
        }
    }
    if let Some(indices) = mesh.indices() {
        out.insert_indices(Indices::U32(indices.iter().map(|i| i as u32).collect()));
    }
    out
}

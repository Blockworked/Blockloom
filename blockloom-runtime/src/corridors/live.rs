//! The corridor being dragged, drawn as it will be. While a grip is held the
//! draft is compiled over and over off the main thread, and the newest whole
//! one stands in for the picture; what it collides with stays the last bake's
//! until the editor has filed the edit. Models set along it wait for that too.

use super::Drawn;
use crate::edit::SceneEditor;
use crate::engine::{ActorId, Engine};
use bevy::asset::RenderAssetUsages;
use bevy::gltf::GltfMaterialName;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use blockloom_core::corridor::kernel::{Bake, compile};
use blockloom_core::corridor::{Source, shelf};
use std::collections::HashMap;

/// The draft of one drag.
struct Draft {
    actor: String,
    /// What the task under way is making, and the newest that is done.
    asked: Option<Source>,
    task: Option<Task<Option<Bake>>>,
    /// What stands in for the picture, and the bake it stands in for.
    stand_in: Option<Entity>,
    over: String,
}

#[derive(Resource, Default)]
pub struct Live(Option<Draft>);

fn mesh(
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    at: Vec<u32>,
) -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(at))
}

/// Keeps the draft up with the drag, and takes it down once the picture of
/// what the drag came to is in the world.
#[allow(clippy::too_many_arguments)]
pub fn follow(
    mut commands: Commands,
    engine: NonSend<Engine>,
    editor: Res<SceneEditor>,
    mut live: ResMut<Live>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    drawn: Query<(Entity, &Drawn), With<ActorId>>,
    children: Query<&Children>,
    looks: Query<(&GltfMaterialName, &MeshMaterial3d<StandardMaterial>)>,
    mut seen: Query<&mut Visibility>,
) {
    let held = editor.shaping();
    let Live(slot) = &mut *live;
    if slot
        .as_ref()
        .is_some_and(|d| held.is_some_and(|h| h != d.actor))
    {
        drop_draft(&mut commands, slot.take());
    }
    let actor = match (held, slot.as_ref()) {
        (Some(actor), _) => actor.to_owned(),
        (None, Some(draft)) => draft.actor.clone(),
        (None, None) => return,
    };
    let Some(corridor) = super::wanted(&engine, &actor) else {
        return drop_draft(&mut commands, slot.take());
    };
    let picture = engine
        .entities
        .get(&actor)
        .and_then(|entity| drawn.get(*entity).ok());
    let key = corridor.baked.as_ref().map_or("", |b| b.key.as_str());
    let draft = slot.get_or_insert_with(|| Draft {
        actor: actor.clone(),
        asked: None,
        task: None,
        stand_in: None,
        over: key.to_owned(),
    });

    if held.is_none() {
        // Let go. An edit that came to a new bake waits for its picture; one
        // put back, or that couldn't be baked, has the old one.
        let baking = corridor.is_draft() && corridor.refused.is_none() && !corridor.by_hand;
        let arriving = key != draft.over && picture.is_some_and(|(_, d)| d.was.is_some());
        if !(baking || arriving) {
            if let Some((_, d)) = picture {
                show(&mut seen, d, Visibility::Inherited);
            }
            drop_draft(&mut commands, slot.take());
        }
        return;
    }

    if let Some(task) = &mut draft.task
        && let Some(done) = block_on(poll_once(task))
    {
        draft.task = None;
        let last = draft.stand_in.take();
        let stands = done.zip(picture).map(|(bake, (entity, d))| {
            let mut known: HashMap<&str, Handle<StandardMaterial>> = HashMap::new();
            for part in children.iter_descendants(d.child) {
                if let Ok((name, look)) = looks.get(part) {
                    known.entry(name.0.as_str()).or_insert(look.0.clone());
                }
            }
            let surfaces = &corridor.source.profile.surfaces;
            let stand_in = commands
                .spawn((Transform::IDENTITY, Visibility::Inherited, ChildOf(entity)))
                .id();
            for batch in bake.pages.into_iter().flat_map(|page| page.batches) {
                let name = surfaces.get(batch.surface).map_or("", |s| s.name.as_str());
                let look = known
                    .entry(name)
                    .or_insert_with(|| materials.add(StandardMaterial::default()));
                let shape = mesh(batch.positions, batch.normals, batch.uvs, batch.indices);
                commands.spawn((
                    Mesh3d(meshes.add(shape)),
                    MeshMaterial3d(look.clone()),
                    ChildOf(stand_in),
                ));
            }
            show(&mut seen, d, Visibility::Hidden);
            stand_in
        });
        if stands.is_none()
            && let Some((_, d)) = picture
        {
            // It can't be built like this: the last good one is what there is.
            show(&mut seen, d, Visibility::Inherited);
        }
        draft.stand_in = stands;
        if let Some(last) = last {
            commands.entity(last).try_despawn();
        }
    }
    // One at a time, always of the newest shape, so none arrives late.
    if draft.task.is_none() && draft.asked.as_ref() != Some(&corridor.source) {
        let source = corridor.source.clone();
        draft.asked = Some(source.clone());
        let dir = engine.project_dir.clone();
        draft.task = Some(AsyncComputeTaskPool::get().spawn(async move {
            let inputs = shelf::inputs(&dir?, &source).ok()?;
            compile(&source, &inputs).ok()
        }));
    }
}

fn show(seen: &mut Query<&mut Visibility>, drawn: &Drawn, how: Visibility) {
    for child in std::iter::once(drawn.child).chain(drawn.was) {
        if let Ok(mut seen) = seen.get_mut(child) {
            seen.set_if_neq(how);
        }
    }
}

fn drop_draft(commands: &mut Commands, draft: Option<Draft>) {
    if let Some(stand_in) = draft.and_then(|d| d.stand_in) {
        commands.entity(stand_in).try_despawn();
    }
}

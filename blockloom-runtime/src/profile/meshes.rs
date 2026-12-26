//! Optional per-frame mesh, camera and motor trace for local profiling runs.
use crate::{
    engine::{ActorId, Engine, PhysicsPose},
    plugin_meshes::PluginMeshes,
    world::WorldCamera,
};
use bevy::{camera::visibility::VisibleEntities, ecs::system::SystemParam, prelude::*};
use serde_json::json;
use std::{
    any::TypeId,
    collections::HashSet,
    fs::File,
    io::{self, Write},
};

pub(super) struct Writer {
    file: File,
    bytes: Vec<u8>,
}

#[cfg(feature = "plugins")]
pub(crate) fn enabled() -> bool {
    std::env::var_os("BLOCKLOOM_PROFILE_MESHES").is_some()
        && std::env::var_os("BLOCKLOOM_PROFILE_SECONDS").is_some()
}

#[derive(SystemParam)]
pub struct Scene<'w, 's> {
    meshes: Option<Res<'w, PluginMeshes>>,
    cameras: Query<
        'w,
        's,
        (
            &'static Camera,
            &'static GlobalTransform,
            &'static VisibleEntities,
        ),
        With<WorldCamera>,
    >,
    actors: Query<
        'w,
        's,
        (
            &'static ActorId,
            &'static Transform,
            Option<&'static PhysicsPose>,
        ),
    >,
}

impl Writer {
    pub(super) fn open() -> Option<Self> {
        let path = std::env::var_os("BLOCKLOOM_PROFILE_MESHES")?;
        match File::create_new(&path) {
            Ok(file) => Some(Self {
                file,
                bytes: Vec::new(),
            }),
            Err(why) => {
                error!(
                    "Cannot create mesh trace ({why}): set BLOCKLOOM_PROFILE_MESHES to a new, writable path"
                );
                None
            }
        }
    }

    pub(super) fn write(
        &mut self,
        engine: &Engine,
        scene: &Scene,
        seconds: f64,
        frame_ms: Option<f64>,
        fixed_ms: Option<f64>,
    ) -> io::Result<()> {
        let mut visible = HashSet::new();
        let mut cameras = Vec::new();
        for (camera, at, draws) in &scene.cameras {
            if camera.is_active {
                visible.extend(draws.get(TypeId::of::<Mesh3d>()).iter().copied());
                cameras.push(json!({"position":at.translation().to_array(),"forward":at.forward().to_array()}));
            }
        }
        let motors = scene
            .actors
            .iter()
            .filter_map(|(id, draw, pose)| {
                let state = blockloom_core::physics::motor::state_of(&id.0)?;
                Some(json!({"actor":id.0,"draw":draw.translation.to_array(),
                "fixed":pose.map(|p|p.0.translation.to_array()),"velocity":state.velocity,
                "carrier":state.carrier,"grounded":state.grounded,"support":state.support}))
            })
            .take(16)
            .collect::<Vec<_>>();
        let record = json!({"seconds":seconds,"frame_ms":frame_ms,"fixed_ms":fixed_ms,
            "tick":engine.contact_ticks,"cameras":cameras,"motors":motors,
            "meshes":scene.meshes.as_ref().map(|m|m.trace(&visible))});
        #[cfg(feature = "plugins")]
        let record = {
            let mut record = record;
            record["collision"] = crate::mesh_installation::counts();
            record["metrics"] = serde_json::Value::Object(
                engine
                    .plugins
                    .diagnostics
                    .metrics()
                    .into_iter()
                    .take(512)
                    .map(|(name, value)| (name, json!(value)))
                    .collect(),
            );
            record
        };
        self.bytes.clear();
        serde_json::to_writer(&mut self.bytes, &record)?;
        self.bytes.push(b'\n');
        self.file.write_all(&self.bytes)
    }
}

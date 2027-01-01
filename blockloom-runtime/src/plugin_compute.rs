//! The render-world half of plugin GPU compute.
//!
//! Plugin modules run on the main thread and the device lives in the render
//! world, so the two meet at a [`ComputeLink`]: the main world files the
//! commands plugins asked for, the render world runs them once a frame on its
//! own device through [`ComputeEngine`], and what comes back (errors, finished
//! reads) waits there for the main world to hand to the plugins.

use crate::bridge;
use crate::engine::Engine;
use crate::plugin_backdrop::BackdropSource;
use bevy::prelude::*;
use bevy::render::mesh::{RenderMesh, allocator::MeshAllocator};
use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use blockloom_plugin_api::backdrop::Backdrop;
use blockloom_plugin_api::compute::{GpuCommand, LoadoutKernel};
use blockloom_plugin_gpu::engine::{ComputeEngine, Report};
use blockloom_protocol::RuntimeMessage;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

const COPY_BYTES_PER_FRAME: u64 = blockloom_plugin_api::mesh::MAX_VERTICES as u64 * 40;
const COPY_MESHES_PER_FRAME: usize = 64;

struct MeshBinding {
    plugin: String,
    buffer: String,
    vertices: u32,
    order: u64,
}

#[derive(Default)]
struct Batch {
    /// A new kernel set for the engine to build.
    kernels: Option<Vec<LoadoutKernel>>,
    commands: Vec<(String, GpuCommand)>,
    /// The run ended: buffers and reads go, kernels stay.
    clear: bool,
    /// Modules replaced since the last extraction.
    reset: BTreeSet<String>,
}

#[derive(Resource, Default)]
struct ComputeFrame {
    batch: Batch,
    backdrop: Option<(String, Backdrop)>,
    epoch: u64,
    visible: HashMap<AssetId<Mesh>, u64>,
}

#[derive(Default)]
struct Link {
    pending: Batch,
    epoch: u64,
    reports: Vec<Report>,
    /// Whether a device is there to compute on, once known.
    available: Option<bool>,
    meshes: HashMap<AssetId<Mesh>, MeshBinding>,
    mesh_order: u64,
    backdrop: Option<(String, Backdrop)>,
    completed_meshes: Vec<(String, u32)>,
}

fn owner(report: &Report) -> &str {
    match report {
        Report::Read { plugin, .. } | Report::Error { plugin, .. } => plugin,
    }
}

impl Link {
    fn clear(&mut self) {
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("GPU run counter exhausted");
        self.pending.clear = true;
        self.pending.commands.clear();
        self.pending.reset.clear();
        self.meshes.clear();
        self.backdrop = None;
        self.completed_meshes.clear();
        self.reports.clear();
    }

    fn replace(&mut self, changed: BTreeSet<String>) {
        if changed.is_empty() {
            return;
        }
        self.pending.commands.retain(|(p, _)| !changed.contains(p));
        self.meshes
            .retain(|_, binding| !changed.contains(&binding.plugin));
        self.completed_meshes.retain(|(p, _)| !changed.contains(p));
        self.backdrop = (self.backdrop.take()).filter(|(p, _)| !changed.contains(p));
        self.reports
            .retain(|r| !owner(r).is_empty() && !changed.contains(owner(r)));
        self.pending.reset.extend(changed);
    }

    fn current_binding(
        &self,
        frame: &ComputeFrame,
        id: &AssetId<Mesh>,
        binding: &MeshBinding,
    ) -> bool {
        self.epoch == frame.epoch
            && frame.visible.get(id) == Some(&binding.order)
            && !self.pending.reset.contains(&binding.plugin)
    }

    fn publish(&mut self, epoch: u64, reports: Vec<Report>) {
        if self.epoch != epoch {
            return;
        }
        let reset = &self.pending.reset;
        self.reports.extend(
            reports.into_iter().filter(|r| {
                reset.is_empty() || (!owner(r).is_empty() && !reset.contains(owner(r)))
            }),
        );
    }
}

/// What the two worlds share.
#[derive(Resource, Clone, Default)]
pub struct ComputeLink(Arc<Mutex<Link>>);

impl ComputeLink {
    pub fn bind_mesh(&self, asset: AssetId<Mesh>, plugin: &str, buffer: &str, vertices: u32) {
        let mut link = self.0.lock().unwrap();
        let order = link.mesh_order;
        link.mesh_order = order.checked_add(1).expect("GPU mesh counter exhausted");
        link.meshes.insert(
            asset,
            MeshBinding {
                plugin: plugin.into(),
                buffer: buffer.into(),
                vertices,
                order,
            },
        );
    }

    pub(crate) fn bound_assets(&self) -> HashSet<AssetId<Mesh>> {
        self.0.lock().unwrap().meshes.keys().copied().collect()
    }
    pub fn unbind_mesh(&self, asset: AssetId<Mesh>) {
        self.0.lock().unwrap().meshes.remove(&asset);
    }

    pub fn has_backdrop(&self) -> bool {
        self.0.lock().unwrap().backdrop.is_some()
    }

    /// `Some(false)` when there is no device to compute on.
    pub fn available(&self) -> Option<bool> {
        self.0.lock().unwrap().available
    }

    fn set_available(&self, available: bool) {
        self.0.lock().unwrap().available = Some(available);
    }
}

pub fn register(app: &mut App) {
    let link = ComputeLink::default();
    app.insert_resource(link.clone()).add_systems(
        Update,
        feed.after(crate::world::pump_editor)
            .before(crate::plugin_meshes::sync),
    );
    match app.get_sub_app_mut(RenderApp) {
        Some(render) => {
            render
                .insert_resource(link)
                .init_resource::<ComputeFrame>()
                .add_systems(ExtractSchedule, extract)
                .add_systems(Render, run.in_set(RenderSystems::PrepareBindGroups));
        }
        // A world without a renderer has nothing to compute on.
        None => link.set_available(false),
    }
}

fn extract(
    link: Res<ComputeLink>,
    mut frame: ResMut<ComputeFrame>,
    meshes: Extract<Query<(&Mesh3d, &ViewVisibility, &InheritedVisibility)>>,
) {
    // Pipelined rendering may run while the next game frame changes this link.
    let mut shared = link.0.lock().unwrap();
    frame.epoch = shared.epoch;
    frame.batch = std::mem::take(&mut shared.pending);
    frame.backdrop.clone_from(&shared.backdrop);
    frame.visible.clear();
    if shared.meshes.is_empty() {
        return;
    }
    for (mesh, view, inherited) in &meshes {
        if inherited.get()
            && view.get()
            && let Some(binding) = shared.meshes.get(&mesh.id())
        {
            frame.visible.insert(mesh.id(), binding.order);
        }
    }
}

#[derive(Default)]
struct CopyBudget {
    bytes: u64,
    meshes: usize,
}

impl CopyBudget {
    fn admit(&mut self, vertices: u32) -> bool {
        let bytes = u64::from(vertices) * 40;
        if self.meshes >= COPY_MESHES_PER_FRAME || self.bytes + bytes > COPY_BYTES_PER_FRAME {
            return false;
        }
        self.bytes += bytes;
        self.meshes += 1;
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    link: Res<ComputeLink>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut engine: Local<Option<ComputeEngine>>,
    allocator: Res<MeshAllocator>,
    meshes: Res<RenderAssets<RenderMesh>>,
    mut frame: ResMut<ComputeFrame>,
    depth: Option<Res<crate::plugin_lod::DepthRequests>>,
    mut copied: Local<HashMap<AssetId<Mesh>, u64>>,
    mut failed: Local<HashSet<String>>,
    mut behind: Option<ResMut<BackdropSource>>,
) {
    let Batch {
        kernels,
        commands,
        clear,
        reset,
    } = std::mem::take(&mut frame.batch);
    if engine.is_none() {
        // Nothing has asked yet: do not build a pipeline cache for no one.
        if kernels.as_ref().is_none_or(Vec::is_empty) && commands.is_empty() {
            return;
        }
        *engine = Some(ComputeEngine::new(
            device.wgpu_device().clone(),
            (**queue).clone(),
        ));
        link.set_available(true);
    }
    let engine = engine.as_mut().unwrap();
    let mut reports = Vec::new();
    if let Some(kernels) = kernels {
        for (plugin, message) in engine.set_kernels_by_owner(&kernels) {
            reports.push(Report::Error { plugin, message });
        }
    }
    if clear {
        engine.clear();
        copied.clear();
        failed.clear();
    }
    for plugin in reset {
        engine.drop_plugin(&plugin);
        failed.remove(&plugin);
    }
    for (plugin, command) in commands {
        if let Err(message) = engine.submit(&plugin, command) {
            reports.push(Report::Error { plugin, message });
        }
    }
    reports.extend(engine.run());
    for report in &reports {
        if let Report::Error { plugin, .. } = report {
            failed.insert(plugin.clone());
        }
    }
    if let Some(behind) = &mut behind {
        let wanted = frame.backdrop.clone();
        // While commands still queue, the last whole picture stays up.
        let ready = wanted.as_ref().and_then(|(plugin, view)| {
            let pixels = engine.mesh_buffer(plugin, &view.buffer, view.words())?;
            Some((view.clone(), pixels.clone()))
        });
        if ready.is_some() || wanted.is_none() || clear {
            behind.0 = ready;
        }
    }
    // Prepared Bevy meshes use position, normal, color in a 40-byte vertex.
    let mut shared = link.0.lock().unwrap();
    if shared.epoch != frame.epoch {
        return;
    }
    copied.retain(|id, order| shared.meshes.get(id).is_some_and(|b| b.order == *order));
    let mut encoder = None;
    let mut completed = Vec::new();
    let mut pending: Vec<_> = shared
        .meshes
        .iter()
        .filter(|(id, binding)| {
            shared.current_binding(&frame, id, binding)
                && depth.as_ref().is_none_or(|depth| depth.allows(id))
                && !copied.contains_key(id)
                && !failed.contains(&binding.plugin)
        })
        .collect();
    pending.sort_unstable_by_key(|(_, binding)| binding.order);
    let mut budget = CopyBudget::default();
    for (id, binding) in pending {
        let MeshBinding {
            plugin,
            buffer,
            vertices,
            ..
        } = binding;
        if budget.meshes == COPY_MESHES_PER_FRAME {
            break;
        }
        let Some(mesh) = meshes.get(*id) else {
            continue;
        };
        let layout = mesh.layout.0.layout();
        if mesh.vertex_count != *vertices
            || mesh.indexed()
            || mesh.primitive_topology() != bevy::mesh::PrimitiveTopology::TriangleList
            || layout.array_stride != 40
            || mesh.layout.0.attribute_ids()
                != [
                    Mesh::ATTRIBUTE_POSITION.id,
                    Mesh::ATTRIBUTE_NORMAL.id,
                    Mesh::ATTRIBUTE_COLOR.id,
                ]
        {
            continue;
        }
        let Some(source) = vertices
            .checked_mul(10)
            .and_then(|n| engine.mesh_buffer(plugin, buffer, n))
        else {
            continue;
        };
        let Some(target) = allocator.mesh_vertex_slice(id) else {
            continue;
        };
        if target.range.end - target.range.start < *vertices {
            continue;
        }
        if !budget.admit(*vertices) {
            // Keep FIFO order among ready meshes, including a large oldest mesh.
            break;
        }
        let encoder = encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("plugin GPU meshes"),
            })
        });
        encoder.copy_buffer_to_buffer(
            source,
            0,
            target.buffer,
            u64::from(target.range.start) * 40,
            u64::from(*vertices) * 40,
        );
        copied.insert(*id, binding.order);
        completed.push((plugin.clone(), *vertices));
    }
    // The allocator borrow and link lock pin both ends until submission.
    if let Some(encoder) = encoder {
        queue.submit([encoder.finish()]);
        shared.completed_meshes.extend(completed);
    }
    shared.publish(frame.epoch, reports);
}

/// Main world: files the plugins' commands and the kernel set with the
/// render world, and hands back what it reports.
fn feed(
    mut engine: NonSendMut<Engine>,
    link: Res<ComputeLink>,
    mut seen: Local<u64>,
    mut warned: Local<bool>,
) {
    let (completed, reports) = {
        let mut shared = link.0.lock().unwrap();
        if engine.plugins.kernels_serial != *seen {
            *seen = engine.plugins.kernels_serial;
            shared.pending.kernels = Some(engine.plugins.loadout.kernels.clone());
        }
        if std::mem::take(&mut engine.plugins.gpu_clear) {
            shared.clear();
        }
        shared.replace(std::mem::take(&mut engine.plugins.gpu_reset));
        if let Some(backdrop) = engine.plugins.backdrop.take() {
            shared.backdrop = backdrop;
        }
        (
            std::mem::take(&mut shared.completed_meshes),
            std::mem::take(&mut shared.reports),
        )
    };
    for (plugin, vertices) in completed {
        let _ = engine.plugins.diagnostics.count(&plugin, "gpu_meshes", 1);
        let _ = engine
            .plugins
            .diagnostics
            .count(&plugin, "gpu_mesh_vertices", i64::from(vertices));
    }
    if !reports.is_empty() {
        crate::plugins::gpu_reports(&mut engine, reports);
    }
    let commands = std::mem::take(&mut engine.plugins.gpu);
    if !commands.is_empty() {
        if link.available() == Some(false) {
            if !std::mem::replace(&mut *warned, true) {
                bridge::send(&RuntimeMessage::Error {
                    actor: String::new(),
                    message: "plugin GPU compute needs a rendering world, and this one has none"
                        .to_string(),
                });
            }
        } else {
            link.0.lock().unwrap().pending.commands.extend(commands);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use crate::plugins::MeshOp;
    use blockloom_core::scene::Mode;
    use blockloom_plugin_api::mesh::{ColliderKind, GpuVertices, MeshData};
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    mod reload;

    fn read(plugin: &str) -> Report {
        Report::Read {
            plugin: plugin.into(),
            tag: "marker".into(),
            buffer: "out".into(),
            offset: 0,
            as_type: blockloom_plugin_api::compute::ReadAs::U32,
            words: vec![11],
        }
    }

    #[test]
    fn clear_blocks_an_extracted_batch_from_rebinding_or_reporting_to_the_next_run() {
        let link = ComputeLink::default();
        let id = AssetId::<Mesh>::default();
        link.bind_mesh(id, "p", "out", 3);
        let mut frame = ComputeFrame::default();
        frame.visible.insert(id, 0);
        {
            let mut shared = link.0.lock().unwrap();
            assert!(shared.current_binding(&frame, &id, &shared.meshes[&id]));
            shared.reports.push(read("p"));
            shared.completed_meshes.push(("p".into(), 3));
            shared.clear();
        }
        link.bind_mesh(id, "p", "out", 3);
        let mut shared = link.0.lock().unwrap();
        shared.publish(frame.epoch, vec![read("p")]);
        assert!(shared.reports.is_empty() && shared.completed_meshes.is_empty());
        assert!(!shared.current_binding(&frame, &id, &shared.meshes[&id]));
        frame.epoch = shared.epoch;
        assert!(!shared.current_binding(&frame, &id, &shared.meshes[&id]));
        frame.visible.insert(id, shared.meshes[&id].order);
        assert!(shared.current_binding(&frame, &id, &shared.meshes[&id]));
    }

    #[test]
    fn reloading_a_module_drops_its_ready_and_late_reports_but_keeps_other_owners() {
        let mut shared = Link::default();
        shared.publish(0, vec![read("p"), read("other")]);
        shared.replace(BTreeSet::from(["p".into()]));
        shared.publish(0, vec![read("p"), read("other")]);
        assert_eq!(shared.reports, [read("other"), read("other")]);
    }

    #[test]
    fn mesh_copy_budget_bounds_bytes_and_submissions_without_starving_large_meshes() {
        let max = blockloom_plugin_api::mesh::MAX_VERTICES as u32;
        let mut budget = CopyBudget::default();
        assert!(budget.admit(max));
        assert!(!budget.admit(3));
        assert_eq!(budget.bytes, COPY_BYTES_PER_FRAME);
        let mut budget = CopyBudget::default();
        for _ in 0..COPY_MESHES_PER_FRAME {
            assert!(budget.admit(3));
        }
        assert!(!budget.admit(3));
        assert!(CopyBudget::default().admit(max));
    }

    fn rendered_app(pipelined: bool) -> App {
        let mut app = App::new();
        let mut plugins = DefaultPlugins
            .set(bevy::window::WindowPlugin {
                primary_window: None,
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::audio::AudioPlugin>();
        if !pipelined {
            plugins =
                plugins.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>();
        }
        app.add_plugins(plugins);
        register(&mut app);
        let began = std::time::Instant::now();
        while app.plugins_state() == bevy::app::PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
            assert!(
                began.elapsed() < std::time::Duration::from_secs(30),
                "renderer initialization timed out"
            );
        }
        app.finish();
        let info = app
            .sub_app(RenderApp)
            .world()
            .resource::<bevy::render::renderer::RenderAdapterInfo>();
        eprintln!(
            "Plugin GPU test on {} ({:?}), pipelined={pipelined}",
            info.name, info.backend
        );
        app.cleanup();
        app
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn gpu_mesh_buffers_copy_into_prepared_bevy_meshes() {
        let mut app = rendered_app(false);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        // The other owner has an invalid declaration. Its failure must leave the triangle visible.
        engine.plugins.kernels_serial = 1;
        engine.plugins.loadout.kernels.push(LoadoutKernel {
            plugin: "other".into(),
            schema: blockloom_plugin_api::compute::KernelSchema {
                name: "missing".into(),
                file: "missing.wgsl".into(),
                description: String::new(),
                entry: "main".into(),
                workgroup_size: [1, 1, 1],
                bindings: vec![],
            },
            source: String::new(),
        });
        let words = vec![
            2.0f32, 0., 0., 0., 0., 1., 1., 0., 0., 1., 3., 0., 0., 0., 0., 1., 1., 0., 0., 1., 2.,
            1., 0., 0., 0., 1., 1., 0., 0., 1.,
        ];
        engine.plugins.gpu = vec![
            (
                "p".into(),
                GpuCommand::Buffer {
                    name: "out".into(),
                    words: 30,
                },
            ),
            (
                "p".into(),
                GpuCommand::Write {
                    buffer: "out".into(),
                    offset: 0,
                    data: words.iter().map(|v| v.to_bits()).collect(),
                },
            ),
        ];
        engine.plugins.meshes.push(MeshOp::Put {
            plugin: "p".into(),
            mesh: MeshData {
                name: "triangle".into(),
                positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
                normals: [0., 0., 1.].repeat(3),
                colors: vec![1.; 12],
                indices: vec![0, 1, 2],
                origin: [0.; 3],
                emission: None,
                roughness: 0.9,
                transition_ms: 0,
                collider: false,
                collider_kind: ColliderKind::Trimesh,
                collider_boxes: Vec::new(),
                member: None,
                blend: Default::default(),
                texture_layers: Vec::new(),
                layers: Vec::new(),
                uvs: Vec::new(),
                texture: None,
                gpu: Some(GpuVertices {
                    buffer: "out".into(),
                    vertices: 3,
                    quads: None,
                }),
                body: None,
                cull_cell: None,
            }
            .into(),
        });
        app.insert_engine(engine)
            .init_resource::<crate::plugin_meshes::PluginMeshes>()
            .add_systems(Update, crate::plugin_meshes::sync);
        crate::plugin_lod::register(&mut app);
        let image = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(Image::new_target_texture(
                32,
                32,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                None,
            ));
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                bevy::core_pipeline::prepass::DepthPrepass,
                bevy::render::occlusion_culling::OcclusionCulling,
                Msaa::Off,
                bevy::camera::RenderTarget::from(image),
                Transform::from_xyz(1.5, 0.5, 5.0).looking_at(Vec3::new(1.5, 0.5, 0.0), Vec3::Y),
            ))
            .id();
        app.world_mut()
            .non_send_mut::<Engine>()
            .plugins
            .meshes
            .push(MeshOp::Visibility {
                plugin: "p".into(),
                name: "triangle".into(),
                visible: false,
            });
        app.update();
        {
            let link = app.world().resource::<ComputeLink>().0.lock().unwrap();
            assert!(
                matches!(link.reports.as_slice(), [Report::Error {plugin, ..}] if plugin == "other")
            );
        }
        for _ in 1..8 {
            app.update();
        }
        assert!(
            !app.world()
                .non_send::<Engine>()
                .plugins
                .diagnostics
                .metrics()
                .iter()
                .any(|(name, _)| name == "plugins/p/gpu_meshes")
        );
        assert_eq!(
            app.world()
                .resource::<ComputeLink>()
                .0
                .lock()
                .unwrap()
                .meshes
                .len(),
            1
        );
        app.world_mut()
            .non_send_mut::<Engine>()
            .plugins
            .meshes
            .push(MeshOp::Visibility {
                plugin: "p".into(),
                name: "triangle".into(),
                visible: true,
            });
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_xyz(100.0, 0.5, 5.0).looking_at(Vec3::new(100.0, 0.5, 0.0), Vec3::Y);
        for _ in 0..8 {
            app.update();
        }
        assert!(
            !app.world()
                .non_send::<Engine>()
                .plugins
                .diagnostics
                .metrics()
                .iter()
                .any(|(name, _)| name == "plugins/p/gpu_meshes")
        );
        app.world_mut()
            .non_send_mut::<Engine>()
            .plugins
            .meshes
            .push(MeshOp::Instances {
                plugin: "p".into(),
                set: blockloom_plugin_api::rendering::InstanceData {
                    name: "visible-copy".into(),
                    mesh: "triangle".into(),
                    positions: vec![100.0, 0.0, 0.0],
                    yaw: vec![],
                    scales: vec![],
                },
            });
        for _ in 0..8 {
            app.update();
        }
        assert!(
            app.world()
                .non_send::<Engine>()
                .plugins
                .diagnostics
                .metrics()
                .iter()
                .any(|(name, value)| name == "plugins/p/gpu_meshes" && *value == 1.0)
        );
        let id = *app
            .world()
            .resource::<ComputeLink>()
            .0
            .lock()
            .unwrap()
            .meshes
            .keys()
            .next()
            .unwrap();
        let render = app.get_sub_app_mut(RenderApp).unwrap();
        let target = {
            let allocator = render.world().resource::<MeshAllocator>();
            let slice = allocator.mesh_vertex_slice(&id).unwrap();
            (slice.buffer.clone(), u64::from(slice.range.start) * 40)
        };
        let device = render.world().resource::<RenderDevice>();
        let queue = render.world().resource::<RenderQueue>();
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 120,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_buffer_to_buffer(&target.0, target.1, &staging, 0, 120);
        queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                tx.send(result).unwrap();
            });
        device
            .wgpu_device()
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        rx.recv().unwrap().unwrap();
        let data = staging.slice(..).get_mapped_range().unwrap();
        assert_eq!(bytemuck::cast_slice::<u8, f32>(&data), words.as_slice());
    }
}

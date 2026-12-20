//! Compute the fresh ambient cubes, leaving scheduling and history to BounceVolume.

use blockloom_core::bounce::{
    BounceLight, BounceSettings, BounceVolume, SURFACE_OFFSET, VoxelScene,
};
use wgpu::util::DeviceExt;

const SHADER: &str = include_str!("../shaders/bounce3d.wgsl");
const MAX_RAYS: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    origin: [f32; 3],
    cell: f32,
    dims: [u32; 3],
    light_count: u32,
    center: [f32; 3],
    ray_count: u32,
    extent: [f32; 3],
    far: f32,
    inverse_rotation: [f32; 4],
    bricks: [u32; 3],
    offset: f32,
}

fn padded([r, g, b]: [f32; 3]) -> [f32; 4] {
    [r, g, b, 0.0]
}

// Negative inverse range marks the sun. Point lights have a constant cone of one.
fn pack_light(light: &BounceLight) -> [[f32; 4]; 3] {
    let inverse = |range: f32| 1.0 / (range * range).max(1e-8);
    match *light {
        BounceLight::Directional {
            direction,
            illuminance,
        } => [
            [0.0, 0.0, 0.0, -1.0],
            direction.normalize_or_zero().extend(0.0).to_array(),
            padded(illuminance),
        ],
        BounceLight::Point {
            position,
            intensity,
            range,
        } => [
            position.extend(inverse(range)).to_array(),
            [0.0; 4],
            [intensity[0], intensity[1], intensity[2], 1.0],
        ],
        BounceLight::Spot {
            position,
            direction,
            intensity,
            range,
            inner,
            outer,
        } => {
            let scale = 1.0 / (inner.min(outer).cos() - outer.cos()).max(1e-4);
            [
                position.extend(inverse(range)).to_array(),
                direction.normalize_or_zero().extend(scale).to_array(),
                [
                    intensity[0],
                    intensity[1],
                    intensity[2],
                    -outer.cos() * scale,
                ],
            ]
        }
    }
}

#[derive(Clone)]
pub(super) struct Compute {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
}

/// Reused until the worker voxelizes new geometry.
pub(super) struct Scene {
    cells: wgpu::Buffer,
    surfaces: wgpu::Buffer,
}

impl Compute {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        let limits = device.limits();
        if limits.max_compute_workgroup_size_x < 64
            || limits.max_compute_invocations_per_workgroup < 64
            || limits.max_compute_workgroup_storage_size < MAX_RAYS * 16
            || limits.max_storage_buffers_per_shader_stage < 7
        {
            return None;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3D bounce"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("3D bounce"),
            layout: None,
            module: &module,
            entry_point: Some("bounce"),
            compilation_options: Default::default(),
            cache: None,
        });
        Some(Self {
            device: device.clone(),
            queue: queue.clone(),
            pipeline,
        })
    }

    fn storage(&self, label: &str, contents: &[u8]) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            })
    }

    fn upload(&self, scene: &VoxelScene) -> Scene {
        let (cells, surfaces) = scene.voxels();
        let mut palette: Vec<_> = surfaces
            .iter()
            .map(|s| [padded(s.albedo), padded(s.emission)])
            .collect();
        // WebGPU needs at least one array element even for an empty scene.
        if palette.is_empty() {
            palette.push([[0.0; 4]; 2]);
        }
        Scene {
            cells: self.storage("Bounce voxels", cells),
            surfaces: self.storage("Bounce surfaces", bytemuck::cast_slice(&palette)),
        }
    }

    /// A failed readback leaves the cursor and all temporal state untouched.
    pub(super) async fn update(
        &self,
        cached: &mut Option<Scene>,
        volume: &mut BounceVolume,
        scene: &VoxelScene,
        lights: &[BounceLight],
        settings: &BounceSettings,
        budget: usize,
    ) -> Option<()> {
        let limits = self.device.limits();
        let max_bytes = limits.max_storage_buffer_binding_size as usize;
        if settings.rays > MAX_RAYS
            || lights.len() * 48 > max_bytes
            || scene.voxels().0.len().next_multiple_of(4) > max_bytes
            || volume.len() * 96 > max_bytes
            || budget.min(volume.len()) > limits.max_compute_workgroups_per_dimension as usize
        {
            return None;
        }
        let (origins, directions) = volume.batch(scene, settings.rays, budget);
        if origins.is_empty() {
            return Some(());
        }
        let params = Params {
            origin: scene.origin.to_array(),
            cell: scene.cell,
            dims: scene.dims,
            light_count: lights.len() as u32,
            center: volume.center.to_array(),
            ray_count: directions.len() as u32,
            extent: (volume.half * 2.0).to_array(),
            far: (scene.max() - scene.origin).length() * 2.0,
            inverse_rotation: volume.rotation.inverse().to_array(),
            bricks: volume.bricks,
            offset: scene.cell * SURFACE_OFFSET,
        };
        let geometry = cached.get_or_insert_with(|| self.upload(scene));
        let mut sources: Vec<_> = lights.iter().map(pack_light).collect();
        if sources.is_empty() {
            sources.push([[0.0; 4]; 3]);
        }
        let history: Vec<_> = volume.cubes().iter().map(|cube| cube.map(padded)).collect();
        let points: Vec<_> = origins
            .into_iter()
            .map(|p| p.map_or([0.0; 4], |v| v.extend(1.0).to_array()))
            .collect();
        let rays: Vec<_> = directions
            .into_iter()
            .map(|d| [d.extend(0.0).to_array(), padded(settings.sky.lookup(d))])
            .collect();
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Bounce parameters"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let size = points.len() as u64 * 6 * 16;
        let buffer = |label, usage| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let output = buffer(
            "Bounce cubes",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let staging = buffer(
            "Bounce readback",
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let buffers = [
            &uniform,
            &geometry.cells,
            &geometry.surfaces,
            &self.storage("Bounce lights", bytemuck::cast_slice(&sources)),
            &self.storage("Bounce history", bytemuck::cast_slice(&history)),
            &self.storage("Bounce origins", bytemuck::cast_slice(&points)),
            &self.storage("Bounce rays", bytemuck::cast_slice(&rays)),
            &output,
        ];
        let entries = std::array::from_fn::<_, 8, _>(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: buffers[i].as_entire_binding(),
        });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3D bounce"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("3D bounce"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(points.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, size);
        self.queue.submit([encoder.finish()]);
        let (tx, rx) = futures_channel::oneshot::channel();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        rx.await.ok()?.ok()?;
        let view = staging.slice(..).get_mapped_range().ok()?;
        let cubes = bytemuck::cast_slice::<u8, [[f32; 4]; 6]>(&view);
        volume.apply_batch(
            cubes
                .iter()
                .map(|cube| (cube[0][3] != 0.0).then(|| cube.map(|[r, g, b, _]| [r, g, b]))),
            settings.hysteresis,
        );
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_validates() {
        assert_eq!(std::mem::size_of::<Params>(), 96);
        blockloom_core::shader_lib::validate(SHADER, &[]).unwrap_or_else(|e| panic!("{e}"));
    }
}

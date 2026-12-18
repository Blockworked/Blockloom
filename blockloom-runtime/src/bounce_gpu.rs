//! The 2D bounce on the graphics card.
//!
//! The processor still lays out the lattice (which cells are walls, how
//! much light leaves each face, how far each cell is from a wall), then
//! [`GpuBounce`] runs the cascades as one compute dispatch a level and reads
//! the field back. The field is small, so it comes back to the processor and
//! takes the same road to the screen as the processor's own, and `light
//! level at` reads the same numbers the screen shows. Where there is no
//! compute (WebGL), the processor runs the whole pass instead.

use blockloom_core::radiance2d::{IndirectField, Lattice, direction, interval_start};
use std::sync::{Arc, Mutex};

/// Cells a side the card takes, where the processor takes
/// [`blockloom_core::radiance2d::MAX_CELLS`].
pub const MAX_CELLS: usize = 256;

const WORKGROUP: u32 = 64;
const TILE: u32 = 8;

/// One level's dispatch, as the shader's `Params`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    probes: [u32; 2],
    upper_probes: [u32; 2],
    spacing: u32,
    upper_spacing: u32,
    dirs: u32,
    upper_dirs: u32,
    level: u32,
    top: u32,
    t0: f32,
    t1: f32,
    strength: f32,
    pad: f32,
}

/// The two compute pipelines and their bindings.
pub struct GpuBounce {
    layout: wgpu::BindGroupLayout,
    cascade: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
}

impl GpuBounce {
    /// The pipelines, or nothing where the device has no compute.
    pub fn new(device: &wgpu::Device) -> Option<Self> {
        let limits = device.limits();
        if limits.max_compute_workgroup_size_x < WORKGROUP
            || limits.max_storage_buffers_per_shader_stage < 4
        {
            return None;
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("2D bounce"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/bounce2d.wgsl").into()),
        });
        let entries = (0..5)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: match binding {
                        0 => wgpu::BufferBindingType::Uniform,
                        3 => wgpu::BufferBindingType::Storage { read_only: false },
                        _ => wgpu::BufferBindingType::Storage { read_only: true },
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect::<Vec<_>>();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("2D bounce"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("2D bounce"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("2D bounce"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Some(Self {
            cascade: pipeline("cascade"),
            resolve: pipeline("resolve"),
            layout,
        })
    }

    /// Queues the cascades over `cells` (from
    /// [`blockloom_core::radiance2d::pack`]) and the read back.
    pub fn start(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lattice: Lattice,
        cells: &[[f32; 4]],
        strength: f32,
    ) -> Pass {
        use wgpu::util::DeviceExt;
        let (w, h) = (lattice.width as u32, lattice.height as u32);
        let levels = lattice.levels.max(1);
        let grid = |i: usize| (w >> i, h >> i, 4u32 << (2 * i));
        let most = (0..levels)
            .map(|i| {
                let (c, r, d) = grid(i);
                u64::from(c * r * d)
            })
            .max()
            .unwrap_or(1)
            .max(u64::from(w * h));
        let storage = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size * 16,
                usage: wgpu::BufferUsages::STORAGE | usage,
                mapped_at_creation: false,
            })
        };
        let cell_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("2D bounce cells"),
            contents: bytemuck::cast_slice(cells),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let table: Vec<[f32; 2]> = (0..levels)
            .flat_map(|i| {
                let n = 4usize << (2 * i);
                (0..n).map(move |a| direction(a, n))
            })
            .collect();
        let directions = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("2D bounce directions"),
            contents: bytemuck::cast_slice(&table),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let rays = [
            storage("2D bounce rays", most, wgpu::BufferUsages::empty()),
            storage("2D bounce rays", most, wgpu::BufferUsages::empty()),
        ];
        let field = storage(
            "2D bounce field",
            u64::from(w * h),
            wgpu::BufferUsages::COPY_SRC,
        );
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("2D bounce read back"),
            size: u64::from(w * h) * 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bind = |params: Params, upper: &wgpu::Buffer, out: &wgpu::Buffer| {
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("2D bounce params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("2D bounce"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: cell_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: upper.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: out.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: directions.as_entire_binding(),
                    },
                ],
            })
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("2D bounce"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("2D bounce"),
                timestamp_writes: None,
            });
            // The top level writes rays[top % 2], each level below reads the
            // one above and writes the other buffer.
            let top = levels - 1;
            pass.set_pipeline(&self.cascade);
            for i in (0..levels).rev() {
                let (cols, rows, dirs) = grid(i);
                let (ucols, urows, udirs) = if i == top { (1, 1, 4) } else { grid(i + 1) };
                let params = Params {
                    size: [w, h],
                    probes: [cols, rows],
                    upper_probes: [ucols, urows],
                    spacing: 1 << i,
                    upper_spacing: 1 << (i + 1),
                    dirs,
                    upper_dirs: udirs,
                    level: i as u32,
                    top: u32::from(i == top),
                    t0: interval_start(i),
                    t1: interval_start(i + 1),
                    strength,
                    pad: 0.0,
                };
                let upper = if i == top {
                    &cell_buffer
                } else {
                    &rays[(i + 1) % 2]
                };
                pass.set_bind_group(0, &bind(params, upper, &rays[i % 2]), &[]);
                pass.dispatch_workgroups((cols * rows * dirs).div_ceil(WORKGROUP), 1, 1);
            }
            let params = Params {
                size: [w, h],
                probes: [w, h],
                upper_probes: [w, h],
                spacing: 1,
                upper_spacing: 1,
                dirs: 4,
                upper_dirs: 4,
                level: 0,
                top: 0,
                t0: 0.0,
                t1: 0.0,
                strength,
                pad: 0.0,
            };
            pass.set_pipeline(&self.resolve);
            pass.set_bind_group(0, &bind(params, &rays[0], &field), &[]);
            pass.dispatch_workgroups(w.div_ceil(TILE), h.div_ceil(TILE), 1);
        }
        encoder.copy_buffer_to_buffer(&field, 0, &staging, 0, u64::from(w * h) * 16);
        queue.submit([encoder.finish()]);
        let done = Arc::new(Mutex::new(None));
        let landed = done.clone();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                *landed.lock().unwrap() = Some(result.is_ok());
            });
        Pass {
            lattice,
            staging,
            done,
        }
    }
}

/// A pass on its way back.
pub struct Pass {
    lattice: Lattice,
    staging: wgpu::Buffer,
    done: Arc<Mutex<Option<bool>>>,
}

impl Pass {
    /// The field once it has landed: `Some(None)` when the read back failed.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Option<IndirectField>> {
        let _ = device.poll(wgpu::PollType::Poll);
        let ok = (*self.done.lock().unwrap())?;
        Some(ok.then(|| self.read()).flatten())
    }

    /// Blocks until the field lands, for the first pass of a scene.
    pub fn wait(self, device: &wgpu::Device) -> Option<IndirectField> {
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        self.poll(device).flatten()
    }

    fn read(&self) -> Option<IndirectField> {
        let data = {
            let view = self.staging.slice(..).get_mapped_range().ok()?;
            bytemuck::cast_slice::<u8, [f32; 4]>(&view)
                .iter()
                .map(|c| [c[0], c[1], c[2]])
                .collect()
        };
        self.staging.unmap();
        Some(IndirectField {
            origin: self.lattice.origin,
            cell: self.lattice.cell,
            width: self.lattice.width,
            height: self.lattice.height,
            data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::light2d::{Light2dSense, Light2dSpec, Occluder, distance_map};
    use blockloom_core::radiance2d::{Surface, indirect, pack};
    use std::time::Instant;

    #[test]
    fn the_bounce_shader_compiles() {
        blockloom_core::shader_lib::validate(include_str!("shaders/bounce2d.wgsl"), &[])
            .unwrap_or_else(|error| panic!("{error}"));
    }

    #[test]
    fn params_match_the_shader_layout() {
        assert_eq!(std::mem::size_of::<Params>(), 64);
    }

    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::default();
        let adapter = bevy::tasks::block_on(
            instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
        )
        .ok()?;
        bevy::tasks::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
    }

    /// Two rooms joined by a doorway, a magenta neon in one, and boxes
    /// scattered through both.
    fn scene() -> (Lattice, Vec<Surface>, Light2dSense) {
        let wall = |x0: f32, y0: f32, x1: f32, y1: f32| Occluder::Box {
            center: [(x0 + x1) * 0.5, (y0 + y1) * 0.5],
            half: [(x1 - x0) * 0.5, (y1 - y0) * 0.5],
            angle: 0.0,
        };
        let mut walls = vec![
            wall(-300.0, -200.0, 300.0, -180.0),
            wall(-300.0, 180.0, 300.0, 200.0),
            wall(-300.0, -200.0, -280.0, 200.0),
            wall(280.0, -200.0, 300.0, 200.0),
            wall(-10.0, -200.0, 10.0, -30.0),
            wall(-10.0, 30.0, 10.0, 200.0),
        ];
        for k in 0..12 {
            let x = -250.0 + 42.0 * k as f32;
            let y = if k % 2 == 0 { -120.0 } else { 110.0 };
            walls.push(Occluder::Box {
                center: [x, y],
                half: [9.0, 6.0],
                angle: 0.3 * k as f32,
            });
        }
        let at = [-150.0, 0.0];
        let light = Light2dSpec {
            color: "#FF00FF".to_string(),
            intensity: 2.0,
            range: 500.0,
            shadows: true,
            softness: 2.0,
            ..Light2dSpec::default()
        }
        .sample(at, 0.0, 2.0, 0.0);
        let sense = Light2dSense {
            enabled: true,
            ambient: [0.05; 3],
            lights: vec![light],
            maps: vec![Some(distance_map(at, 500.0, &walls))],
            ..Light2dSense::default()
        };
        let surfaces = walls
            .iter()
            .map(|o| Surface {
                occluder: *o,
                albedo: [0.6, 0.6, 0.6],
            })
            .collect();
        (
            Lattice::around([0.0, 0.0], [320.0, 220.0], 8.0),
            surfaces,
            sense,
        )
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn a_fine_lattice_on_the_card() {
        let Some((device, queue)) = device() else {
            panic!("no adapter");
        };
        let gpu = GpuBounce::new(&device).expect("compute");
        let (_, surfaces, sense) = scene();
        let lattice = Lattice::around_within([0.0, 0.0], [664.0, 514.0], 4.0, MAX_CELLS);
        assert!(lattice.width <= MAX_CELLS && lattice.height <= MAX_CELLS);
        let direct = |p: [f32; 2]| sense.direct_at(p);
        let began = Instant::now();
        let cells = pack(lattice, &surfaces, &direct);
        let packed = began.elapsed();
        gpu.start(&device, &queue, lattice, &cells, 1.5)
            .wait(&device)
            .unwrap();
        let began = Instant::now();
        let field = gpu
            .start(&device, &queue, lattice, &cells, 1.5)
            .wait(&device)
            .unwrap();
        eprintln!(
            "{}x{} cells of {}, {} levels: pack {packed:?}, card {:?}",
            lattice.width,
            lattice.height,
            lattice.cell,
            lattice.levels,
            began.elapsed()
        );
        assert!(field.data.iter().any(|c| c[0] > 0.0));
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn the_card_matches_the_processor() {
        let Some((device, queue)) = device() else {
            panic!("no adapter");
        };
        let gpu = GpuBounce::new(&device).expect("compute");
        let (lattice, surfaces, sense) = scene();
        let direct = |p: [f32; 2]| sense.direct_at(p);
        let began = Instant::now();
        let cpu = indirect(lattice, &surfaces, &direct, 1.5);
        let cpu_time = began.elapsed();
        let cells = pack(lattice, &surfaces, &direct);
        // Once to build the pipelines, then timed.
        gpu.start(&device, &queue, lattice, &cells, 1.5)
            .wait(&device)
            .unwrap();
        let began = Instant::now();
        let card = gpu
            .start(&device, &queue, lattice, &cells, 1.5)
            .wait(&device)
            .unwrap();
        let gpu_time = began.elapsed();
        eprintln!(
            "{}x{} cells, {} levels: processor {cpu_time:?}, card {gpu_time:?}",
            lattice.width, lattice.height, lattice.levels
        );
        assert_eq!(card.data.len(), cpu.data.len());
        let (mut diff, mut total) = (0.0f64, 0.0f64);
        for (a, b) in card.data.iter().zip(&cpu.data) {
            for k in 0..3 {
                diff += f64::from(a[k] - b[k]).powi(2);
                total += f64::from(b[k]).powi(2);
            }
        }
        assert!(total > 0.0, "the processor saw no bounce");
        let rms = (diff / total).sqrt();
        eprintln!("relative RMS {rms:.6}");
        assert!(rms < 1e-4, "the card is {rms} off the processor");
    }
}

use super::*;
use bevy::tasks::block_on;
use blockloom_core::simulation::{Init, Node, Op, Preset};
use std::time::Instant;

fn wait(device: &wgpu::Device) {
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
}

fn resolve(batch: &Batch) -> u64 {
    let device = &batch.device;
    let make = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("simulation qualification"),
            size: 16,
            usage,
            mapped_at_creation: false,
        })
    };
    use wgpu::BufferUsages as U;
    let gpu = make(U::QUERY_RESOLVE | U::COPY_SRC);
    let cpu = make(U::MAP_READ | U::COPY_DST);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.resolve_query_set(batch.timestamps.as_ref().unwrap(), 0..2, &gpu, 0);
    encoder.copy_buffer_to_buffer(&gpu, 0, &cpu, 0, 16);
    batch.queue.submit([encoder.finish()]);
    cpu.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    wait(device);
    let view = cpu.slice(..).get_mapped_range().unwrap();
    let pair = view.as_chunks::<8>().0;
    let ticks = u64::from_ne_bytes(pair[1]).wrapping_sub(u64::from_ne_bytes(pair[0]));
    drop(view);
    cpu.unmap();
    (ticks as f64 * f64::from(batch.queue.get_timestamp_period())) as u64
}

fn summary(mut ns: Vec<u64>) -> [u64; 3] {
    ns.sort_unstable();
    [50, 95, 99].map(|p| ns[(ns.len() * p).div_ceil(100) - 1])
}

fn measure(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, graph: &Graph) {
    wait(device);
    let memory = || {
        device
            .generate_allocator_report()
            .map(|r| (r.total_allocated_bytes, r.total_reserved_bytes))
    };
    let (baseline, reserved) = memory().unzip();
    let start = Instant::now();
    let plan = graph.compile().unwrap();
    let compile = start.elapsed();
    let start = Instant::now();
    let mut batch = Batch::compile(device, queue, plan.clone()).unwrap();
    let pipeline = start.elapsed();
    batch.timestamps = Some(device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("simulation batch"),
        ty: wgpu::QueryType::Timestamp,
        count: 2,
    }));
    let mut state = plan.initial();
    let (mut peak, mut pool) = (0, 0);
    let (mut cpu, mut gpu, mut latency, mut encode, mut acceptance) =
        (vec![], vec![], vec![], vec![], vec![]);
    for step in 0..105 {
        let ticket = Ticket {
            epoch: 5,
            revision: plan.revision.clone(),
            step,
        };
        let start = Instant::now();
        let expected = plan.reference(&state).unwrap();
        let reference = start.elapsed();
        let start = Instant::now();
        batch.submit(ticket.clone(), &state).unwrap();
        let submit = start.elapsed();
        if step < 5 {
            if let Some((used, capacity)) = memory() {
                peak = peak.max(used);
                pool = pool.max(capacity);
            }
            assert!(batch.submit(ticket.clone(), &state).is_err());
        }
        wait(device);
        let reply = batch.poll().expect("callback and maps retired");
        let elapsed = start.elapsed();
        assert_eq!(reply.ticket, ticket);
        let words = reply.result.unwrap();
        let start = Instant::now();
        let actual = plan.accept(&state, &words).unwrap();
        let accept = start.elapsed();
        assert_eq!(actual, expected);
        assert_eq!(batch.engine.pending_reads(), 0);
        assert_eq!(batch.engine.held_words(OWNER), 0);
        assert!(batch.poll().is_none());
        state = actual.next;
        let span = resolve(&batch);
        if step >= 5 {
            cpu.push(reference.as_nanos() as u64);
            gpu.push(span);
            encode.push(submit.as_nanos() as u64);
            latency.push(elapsed.as_nanos() as u64);
            acceptance.push(accept.as_nanos() as u64);
        }
    }
    drop(batch);
    queue.submit([]);
    wait(device);
    let (end, retained) = memory().unzip();
    eprintln!("{label}: reserved={reserved:?}/{pool}/{retained:?}");
    eprintln!(
        "{label}: compile={compile:?} pipeline={pipeline:?} allocator={baseline:?}/{peak}/{end:?} {:?} p50/95/99 ns CPU={:?} GPU={:?} submit={:?} readback={:?} accept={:?}",
        plan.budget,
        summary(cpu),
        summary(gpu),
        summary(encode),
        summary(latency),
        summary(acceptance)
    );
    if let (Some(before), Some(after)) = (baseline, end) {
        assert!(peak > before);
        assert!(after <= before, "live allocations remain after retirement");
        if label == "full" {
            let b = plan.budget;
            let bytes = b.storage_bytes + b.upload_bytes + b.readback_bytes;
            let extra = (peak - before).saturating_sub(bytes);
            assert!(
                extra < b.upload_bytes,
                "unexpected second upload copy: {extra} extra bytes"
            );
        }
    }
}
#[test]
#[ignore = "requires a hardware Vulkan adapter with timestamp queries"]
fn hardware_simulation() {
    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..default()
    }))
    .expect("hardware adapter required");
    let info = adapter.get_info();
    eprintln!("{info:?}");
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    assert!(matches!(
        info.device_type,
        wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
    ));
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: wgpu::Features::TIMESTAMP_QUERY
            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
        ..default()
    }))
    .unwrap();
    let limits = device.limits();
    eprintln!(
        "storage={} binding={} threads={} groups={}",
        limits.max_storage_buffers_per_shader_stage,
        limits.max_storage_buffer_binding_size,
        limits.max_compute_invocations_per_workgroup,
        limits.max_compute_workgroups_per_dimension
    );
    let mut graph = Graph::preset(Preset::Fireflies);
    measure(&device, &queue, "fireflies", &graph);
    measure(&device, &queue, "islands", &Graph::preset(Preset::Islands));
    measure(&device, &queue, "ink", &Graph::preset(Preset::Ink));
    graph.nodes[0].op = Op::Delay {
        init: Init::Particles {
            count: 65535,
            seed: 0,
        },
    };
    measure(&device, &queue, "tail", &graph);
    let mut mixed = Graph::preset(Preset::Ink);
    let mut terrain = Graph::preset(Preset::Islands).nodes.remove(0);
    terrain.id = 4;
    terrain.op = Op::Terrain {
        width: 96,
        height: 54,
        seed: u32::MAX,
    };
    mixed.nodes.push(terrain);
    mixed.nodes.push(blockloom_core::simulation::Node {
        id: 5,
        op: Op::Blend { weight: 25 },
        inputs: vec![3, 4],
        position: [0, 0],
    });
    mixed.output = 5;
    assert_eq!(mixed.compile().unwrap().readbacks.len(), 2);
    measure(&device, &queue, "two reads", &mixed);
    let full = full_batch(256, 256, 16);
    let budget = full.compile().unwrap().budget;
    assert_eq!(budget.storage_bytes, 4 << 20);
    assert_eq!(budget.upload_bytes, 1 << 20);
    assert_eq!(budget.readback_bytes, 1 << 20);
    measure(&device, &queue, "full", &full);
    let old = graph.compile().unwrap();
    let mut batch = Batch::compile(&device, &queue, old.clone()).unwrap();
    let ticket = Ticket {
        epoch: 1,
        revision: old.revision.clone(),
        step: 0,
    };
    batch.submit(ticket, &old.initial()).unwrap();
    graph.nodes[1].op = Op::Drift { dx: -7, dy: 0 };
    let new = graph.compile().unwrap();
    assert_ne!(old.revision, new.revision);
    assert_eq!(
        old.stages[0].kernel.schema.name,
        new.stages[0].kernel.schema.name
    );
    let current = Ticket {
        epoch: 2,
        revision: new.revision.clone(),
        step: 0,
    };
    let mut mailbox = Mailbox::default();
    mailbox.start(current.clone(), &new, &Arc::new(new.initial()));
    assert!(batch.engine.held_words(OWNER) > 0);
    wait(&device);
    let stale = batch.poll().unwrap();
    assert!(
        new.accept(&new.initial(), stale.result.as_ref().unwrap())
            .is_err()
    );
    mailbox.finish(stale);
    assert!(mailbox.take(&current).is_none());
    drop(batch);
    let mut batch = Batch::compile(&device, &queue, new.clone()).unwrap();
    batch.submit(current.clone(), &new.initial()).unwrap();
    wait(&device);
    mailbox.finish(batch.poll().unwrap());
    let words = mailbox.take(&current).unwrap().result.unwrap();
    new.accept(&new.initial(), &words).unwrap();
    assert!(mailbox.take(&current).is_none());
    drop(batch);
    boundary_cases(&device, &queue);
    failed_stage(&device, &queue);
    replace_device(&instance, &device, &queue);
}

fn failed_stage(device: &wgpu::Device, queue: &wgpu::Queue) {
    let mut graph = Graph::preset(Preset::Ink);
    let plan = graph.compile().unwrap();
    let before = plan.reference(&plan.initial()).unwrap().next;
    let expected = plan.reference(&before).unwrap();
    // Exercise a missing final pass, then an otherwise valid pass with the wrong shift.
    graph.nodes[2].op = Op::Flow { dx: -1, dy: 0 };
    let wrong = graph.compile().unwrap();
    for missing in [true, false] {
        let mut batch = Batch::compile(device, queue, plan.clone()).unwrap();
        let mut kernels: Vec<_> = wrong.stages.iter().map(|s| s.kernel.clone()).collect();
        if missing {
            kernels.pop();
        }
        assert!(batch.engine.set_kernels(&kernels).is_empty());
        let link = Link::default();
        let mut chain = Chain {
            plan: plan.clone(),
            state: Arc::new(before.clone()),
            gpu: true,
            cpu: true,
            waiting: 0,
            elapsed: 0.,
        };
        assert!(chain.advance(&link, 3, 1.).unwrap().is_none());
        let request = link.0.lock().unwrap().request.take().unwrap();
        batch.submit(request.ticket, &request.state).unwrap();
        wait(device);
        let reply = batch.poll().unwrap();
        assert_eq!(batch.engine.pending_reads(), 0);
        assert_eq!(batch.engine.held_words(OWNER), 0);
        if missing {
            assert!(reply.result.is_err());
            assert!(batch.engine.dispatched() > 0);
            assert!(batch.engine.dispatched() < plan.budget.invocations);
        } else {
            let words = reply.result.as_ref().unwrap();
            assert_eq!(batch.engine.dispatched(), plan.budget.invocations);
            assert!(plan.accept(&before, words).unwrap_err().contains("Node 3"));
        }
        link.0.lock().unwrap().finish(reply);
        assert_eq!(chain.advance(&link, 3, 1.).unwrap().unwrap(), expected);
        assert!(!chain.gpu);
        assert_eq!(*chain.state, before);
    }
    eprintln!("Partial dispatch and wrong values both retired and fell back from step 1");
}

// Release a real old batch on its own device, including an answer already in the mailbox.
fn replace_device(instance: &wgpu::Instance, old: &wgpu::Device, queue: &wgpu::Queue) {
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..default()
    }))
    .unwrap();
    let (new, next_queue) = block_on(adapter.request_device(&Default::default())).unwrap();
    assert_ne!(old, &new);
    let plan = Graph::preset(Preset::Ink).compile().unwrap();
    let state = Arc::new(plan.initial());
    let ticket = |epoch| Ticket {
        epoch,
        revision: plan.revision.clone(),
        step: 0,
    };
    for ready in [false, true] {
        let link = Link::default();
        let mut cache = None;
        link.0.lock().unwrap().start(ticket(1), &plan, &state);
        drive_batch(&link, old, queue, &mut cache);
        assert!(cache.as_ref().unwrap().flight.is_some());
        wait(old);
        if ready {
            drive_batch(&link, old, queue, &mut cache);
            assert!(
                link.0
                    .lock()
                    .unwrap()
                    .reply
                    .as_ref()
                    .unwrap()
                    .result
                    .is_ok()
            );
        }
        drive_batch(&link, &new, &next_queue, &mut cache);
        assert!(cache.is_none());
        let stale = link.0.lock().unwrap().take(&ticket(1)).unwrap();
        assert!(stale.result.unwrap_err().contains("GPU changed"));

        // Only the newest unsubmitted request survives a burst of replacements.
        for epoch in 2..=64 {
            link.0.lock().unwrap().start(ticket(epoch), &plan, &state);
        }
        drive_batch(&link, &new, &next_queue, &mut cache);
        assert_eq!(
            cache.as_ref().unwrap().flight.as_ref().unwrap().ticket,
            ticket(64)
        );
        wait(&new);
        drive_batch(&link, &new, &next_queue, &mut cache);
        let reply = link.0.lock().unwrap().take(&ticket(64)).unwrap();
        assert_eq!(
            plan.accept(&state, &reply.result.unwrap()).unwrap(),
            plan.reference(&state).unwrap()
        );
        *link.0.lock().unwrap() = Mailbox::default();
        drive_batch(&link, &new, &next_queue, &mut cache);
        assert!(cache.is_none());
    }
    eprintln!("Device replacement dropped pending and mapped work, newest generation matched");
}

// Each retained version and the visible one must match at every single step.
fn boundary_cases(device: &wgpu::Device, queue: &wgpu::Queue) {
    let run = |graph: Graph| {
        let plan = graph.compile().unwrap();
        let mut batch = Batch::compile(device, queue, plan.clone()).unwrap();
        let mut state = plan.initial();
        for step in 0..4 {
            let ticket = Ticket {
                epoch: 1,
                revision: plan.revision.clone(),
                step,
            };
            batch.submit(ticket, &state).unwrap();
            wait(device);
            let reply = batch.poll().unwrap();
            let reads = reply.result.unwrap();
            let frame = plan.accept(&state, &reads).unwrap();
            assert_eq!(frame, plan.reference(&state).unwrap());
            state = frame.next;
        }
    };
    let mut particles = Graph::preset(Preset::Fireflies);
    particles.nodes[1].op = Op::Drift {
        dx: -32768,
        dy: 32767,
    };
    for count in [1, 63, 64, 65, 65536] {
        particles.nodes[0].op = Op::Delay {
            init: Init::Particles {
                count,
                seed: u32::MAX,
            },
        };
        run(particles.clone());
    }
    for (width, height) in [(1, 1), (1, 127), (129, 1), (17, 5), (256, 256)] {
        run(full_batch(width, height, 8));
    }
    run(full_batch(256, 128, 32));

    // All three ceilings at once. One terrain, four shifts, one diffusion and ten terraces.
    let mut graph = Graph::preset(Preset::Islands);
    graph.nodes.truncate(1);
    graph.nodes[0].op = Op::Terrain {
        width: 256,
        height: 256,
        seed: 103,
    };
    for id in 2..=16 {
        let op = match id {
            2..=5 => Op::Flow {
                dx: id as i32,
                dy: -2,
            },
            6 => Op::Diffuse { divisor: 4 },
            _ => Op::Terrace { levels: 30 + id },
        };
        graph.nodes.push(Node {
            id,
            op,
            inputs: vec![id - 1],
            position: [0; 2],
        });
    }
    graph.output = 16;
    let budget = graph.compile().unwrap().budget;
    assert_eq!(budget.storage_bytes, 4 << 20);
    assert_eq!(budget.invocations, 1 << 20);
    assert_eq!(budget.work, 1 << 25);
    run(graph);
    // A shuffled recipe checked separately with unbounded integer interpolation and face gathers.
    let init = Init::Ink {
        width: 4,
        height: 4,
        seed: u32::MAX,
    };
    let terrain = Op::Terrain {
        width: 4,
        height: 4,
        seed: u32::MAX,
    };
    let known = Graph {
        nodes: vec![
            node(1, Op::Diffuse { divisor: 17 }, &[87]),
            node(2, Op::Terrace { levels: 64 }, &[6]),
            node(87, Op::Delay { init }, &[3]),
            node(6, terrain, &[]),
            node(3, Op::Flow { dx: 6, dy: -3 }, &[1]),
            node(5, Op::Blend { weight: 57 }, &[3, 2]),
        ],
        output: 5,
        ..Graph::preset(Preset::Ink)
    };
    let plan = known.compile().unwrap();
    assert_eq!(
        plan.reference(&plan.initial()).unwrap().output,
        [
            3498, 4150, 34838, 16014, 18792, 39667, 34132, 39247, 22241, 27987, 45723, 38284,
            19618, 11171, 41059, 5506
        ]
    );
    run(known);
    eprintln!("13 boundary graphs matched, including maximum nodes, work, dispatch and storage");
}

fn node(id: u32, op: Op, inputs: &[u32]) -> Node {
    Node {
        id,
        op,
        inputs: inputs.to_vec(),
        position: [0; 2],
    }
}

fn full_batch(width: u32, height: u32, nodes: u32) -> Graph {
    let init = |seed| Init::Ink {
        width,
        height,
        seed,
    };
    // Four separate reads and four uploads, exactly 1 MiB each at maximum size.
    let mut graph = Graph {
        nodes: vec![
            node(1, Op::Delay { init: init(77) }, &[5]),
            node(2, Op::Delay { init: init(11) }, &[6]),
            node(3, Op::Delay { init: init(0) }, &[7]),
            node(4, Op::Seed { init: init(99) }, &[]),
            node(5, Op::Flow { dx: -256, dy: 256 }, &[3]),
            node(6, Op::Diffuse { divisor: 4 }, &[1]),
            node(7, Op::Blend { weight: 99 }, &[2, 4]),
            node(8, Op::Terrace { levels: 256 }, &[3]),
        ],
        output: 8,
        ..Graph::preset(Preset::Ink)
    };
    for id in 9..=nodes {
        // Both ports may read the same immutable version. Only the destination is new.
        graph
            .nodes
            .push(node(id, Op::Blend { weight: 75 }, &[id - 1, id - 1]));
    }
    graph.output = nodes;
    graph
}

#[test]
fn simulation_decode_requires_exact_owner_type_range_and_count() {
    use blockloom_core::simulation::Preset;
    let plan = Graph::preset(Preset::Fireflies).compile().unwrap();
    let valid = || Report::Read {
        plugin: OWNER.into(),
        tag: slot(plan.output),
        buffer: slot(plan.output),
        offset: 0,
        as_type: ReadAs::U32,
        words: vec![0; plan.shape.words() as usize],
    };
    assert!(decode(&plan, vec![valid()]).is_ok());
    assert!(decode(&plan, vec![]).is_err());
    assert!(decode(&plan, vec![valid(), valid()]).is_err());
    for issue in 0..6 {
        let mut report = valid();
        let Report::Read {
            plugin,
            tag,
            buffer,
            offset,
            as_type,
            words,
        } = &mut report
        else {
            unreachable!()
        };
        match issue {
            0 => plugin.clear(),
            1 => tag.clear(),
            2 => buffer.clear(),
            3 => *offset = 1,
            4 => *as_type = ReadAs::F32,
            _ => words.clear(),
        }
        assert!(decode(&plan, vec![report]).is_err());
    }
    assert!(
        decode(
            &plan,
            vec![
                valid(),
                Report::Error {
                    plugin: OWNER.into(),
                    message: "partial dispatch".into(),
                }
            ]
        )
        .is_err()
    );
}

#[test]
#[ignore = "needs an offscreen renderer with compute support"]
fn offscreen_publication_reload_and_stop() {
    use crate::engine::InsertEngine;
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    use bevy::render::{
        Render, RenderApp, RenderSystems, render_asset::RenderAssets, texture::GpuImage,
    };
    use blockloom_core::scene::Mode;
    for (mode, pipelined) in [(Mode::TwoD, true), (Mode::ThreeD, false)] {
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
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, mode);
        engine.rebuild = false;
        engine.running = true;
        let mut graph = Graph::preset(Preset::Islands);
        // Any failure would hide the outlet and make the pixel comparison fail.
        graph.fallback = Fallback::Hide;
        engine.project.simulation = Some(graph.clone());
        app.insert_engine(engine);
        app.init_resource::<Trace>();
        super::super::register(&mut app);
        let prepared = Arc::new(Mutex::new(Vec::<AssetId<Image>>::new()));
        let render_images = prepared.clone();
        app.sub_app_mut(RenderApp).add_systems(
            Render,
            (move |images: Res<RenderAssets<GpuImage>>| {
                *render_images.lock().unwrap() = images.iter().map(|(id, _)| id).collect();
            })
            .in_set(RenderSystems::Cleanup),
        );
        let start = Instant::now();
        while app.plugins_state() == bevy::app::PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
            assert!(start.elapsed().as_secs() < 30);
        }
        app.finish();
        app.cleanup();
        let mut image =
            Image::new_target_texture(640, 360, wgpu::TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= wgpu::TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        let target = bevy::camera::RenderTarget::from(image.clone());
        if mode.is_3d() {
            app.world_mut().spawn((
                Camera3d::default(),
                target,
                Msaa::Off,
                Transform::from_xyz(0., 0., 5.),
            ));
        } else {
            app.world_mut().spawn((Camera2d, target, Msaa::Off));
        }
        let pixels = Arc::new(Mutex::new(Vec::new()));
        let capture = pixels.clone();
        app.world_mut().spawn(Readback::texture(image)).observe(
            move |event: On<ReadbackComplete>| {
                *capture.lock().unwrap() = event.data.clone();
            },
        );
        let render = |app: &mut App| {
            for _ in 0..32 {
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
            let frame = pixels.lock().unwrap().clone();
            assert_eq!(frame.len(), 640 * 360 * 4);
            frame
        };
        let outlets = |app: &App| {
            app.world()
                .resource::<Assets<Image>>()
                .iter()
                .filter(|(_, image)| image.texture_descriptor.label == Some("simulation/outlet"))
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        let current = |app: &App| {
            let ids = outlets(app);
            assert_eq!(ids.len(), 1);
            assert!(prepared.lock().unwrap().contains(&ids[0]));
            ids[0]
        };
        let gpu = render(&mut app);
        let receipt = |app: &App| app.world().resource::<Trace>().summary().unwrap();
        assert_eq!(receipt(&app)["gpu_checked_steps"], 1);
        assert_eq!(receipt(&app)["cpu_steps"], 0);
        assert_eq!(receipt(&app)["revision"], graph.compile().unwrap().revision);
        let first = current(&app);
        assert!(gpu.chunks_exact(4).any(|p| p != &gpu[0..4]));
        let load = |app: &mut App, graph: Graph| {
            let mut e = app.world_mut().non_send_mut::<Engine>();
            e.document += 1;
            e.project.simulation = Some(graph);
        };
        graph.gpu = false;
        graph.fallback = Fallback::Cpu;
        load(&mut app, graph.clone());
        let cpu = render(&mut app);
        assert_eq!(receipt(&app)["gpu_checked_steps"], 0);
        assert_eq!(receipt(&app)["cpu_steps"], 1);
        assert!(receipt(&app)["gpu_request_to_publish_ms"].is_null());
        let second = current(&app);
        assert_ne!(first, second);
        assert!(!prepared.lock().unwrap().contains(&first));
        assert!(
            gpu == cpu,
            "{mode:?} rendered different pixels on GPU and CPU"
        );
        graph.gpu = true;
        graph.fallback = Fallback::Hide;
        load(&mut app, graph.clone());
        app.update();
        if let Op::Terrain { seed, .. } = &mut graph.nodes[0].op {
            *seed += 1;
        }
        load(&mut app, graph);
        let reloaded = render(&mut app);
        let third = current(&app);
        assert_ne!(second, third);
        assert!(!prepared.lock().unwrap().contains(&second));
        assert!(reloaded != gpu);
        let animation = if mode.is_3d() {
            Preset::Ink
        } else {
            Preset::Fireflies
        };
        let animated_id = animated_outlet(&mut app, animation);
        let trace = receipt(&app);
        assert_eq!(trace["gpu_checked_steps"], 24);
        assert!(trace["gpu_request_to_publish_ms"]["p95"].as_f64().unwrap() > 0.);
        assert_eq!(trace["cpu_steps"], 0);
        assert!(!prepared.lock().unwrap().contains(&third));
        assert_eq!(current(&app), animated_id);
        app.world_mut().non_send_mut::<Engine>().running = false;
        let stopped = render(&mut app);
        assert!(app.world().resource::<Trace>().summary().is_none());
        assert!(outlets(&app).is_empty());
        assert!(!prepared.lock().unwrap().contains(&animated_id));
        assert!(stopped.chunks_exact(4).all(|p| p == &stopped[0..4]));
        eprintln!(
            "{mode:?}, pipelined={pipelined}: GPU and CPU frame match, new seed differs, stop clear"
        );
    }
}

fn animated_outlet(app: &mut App, preset: Preset) -> AssetId<Image> {
    use std::time::Duration;
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(34),
    ));
    let mut graph = Graph::preset(preset);
    graph.fallback = Fallback::Hide;
    let plan = graph.compile().unwrap();
    let mut state = plan.initial();
    let mut last = None;
    let mut gaps = Vec::new();
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.document += 1;
        engine.project.simulation = Some(graph);
    }
    let image = |app: &mut App| {
        // An old image can still be retiring after its entity was despawned.
        let world = app.world_mut();
        let mut sprites = world.query::<&Sprite>();
        let mut meshes = world.query::<&MeshMaterial3d<StandardMaterial>>();
        let materials = world.resource::<Assets<StandardMaterial>>();
        let images = world.resource::<Assets<Image>>();
        let mut live =
            sprites
                .iter(world)
                .map(|sprite| sprite.image.id())
                .chain(meshes.iter(world).filter_map(|mesh| {
                    Some(materials.get(&mesh.0)?.base_color_texture.as_ref()?.id())
                }))
                .filter_map(|id| Some((id, images.get(id)?)))
                .filter(|(_, img)| img.texture_descriptor.label == Some("simulation/outlet"));
        let current = live.next().map(|(id, img)| (id, img.data.clone().unwrap()));
        assert!(live.next().is_none(), "two generations visible together");
        current
    };
    for step in 0..24 {
        let expected = plan.reference(&state).unwrap();
        let pixels = outlet::pixels(&plan, &expected.output).2;
        let mut gap = 0;
        loop {
            app.update();
            gap += 1;
            assert!(gap < 120, "{preset:?} missing step {step}");
            let next = image(app);
            if step == 0 && gap == 1 {
                assert!(next.is_none(), "old outlet still attached after reload");
                let retiring = app
                    .world()
                    .resource::<Assets<Image>>()
                    .iter()
                    .filter(|(_, img)| img.texture_descriptor.label == Some("simulation/outlet"))
                    .count();
                eprintln!(
                    "{preset:?}: 0 live outputs, {retiring} retiring after scene replacement"
                );
            }
            if next == last {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            let (id, data) = next.as_ref().expect("lost the previous frame");
            assert!(data == &pixels, "{preset:?} mixed or wrong step {step}");
            if let Some((previous, _)) = last {
                assert_eq!(*id, previous);
            }
            last = next;
            gaps.push(gap);
            break;
        }
        if step == 5 {
            app.world_mut().non_send_mut::<Engine>().paused = true;
            for _ in 0..6 {
                app.update();
                assert!(last == image(app));
            }
            app.world_mut().non_send_mut::<Engine>().paused = false;
        }
        state = expected.next;
    }
    eprintln!(
        "{preset:?}: 24 GPU publications, p50/95/99 updates between steps {:?}",
        summary(gaps)
    );
    last.unwrap().0
}

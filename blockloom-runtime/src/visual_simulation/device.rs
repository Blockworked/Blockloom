//! A private command namespace on Bevy's device. Only a compiled plan can submit work.

use super::*;
use blockloom_plugin_api::compute::{GpuCommand, ReadAs};
use blockloom_plugin_gpu::engine::{ComputeEngine, Report};
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};

fn slot(index: usize) -> String {
    format!("v{index}")
}

// Native wgpu resolves error scopes synchronously. Decline a deferred backend.
fn checked<T>(device: &wgpu::Device, f: impl FnOnce() -> T) -> Result<T, String> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = f();
    for scope in [validation, internal, memory] {
        match std::pin::pin!(scope.pop()).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(None) => {}
            Poll::Ready(Some(e)) => return Err(format!("GPU validation failed: {e}")),
            Poll::Pending => return Err("Deferred validation: use the CPU reference".into()),
        }
    }
    Ok(result)
}

struct Flight {
    ticket: Ticket,
    completed: Arc<AtomicBool>,
    reports: Vec<Report>,
    failure: Option<String>,
}

pub(super) struct Batch {
    device: wgpu::Device,
    queue: wgpu::Queue,
    engine: ComputeEngine,
    plan: Plan,
    flight: Option<Flight>,
    #[cfg(test)]
    timestamps: Option<wgpu::QuerySet>,
}

impl Batch {
    fn compile(device: &wgpu::Device, queue: &wgpu::Queue, plan: Plan) -> Result<Self, String> {
        if !plan.gpu {
            return Err("GPU disabled for this graph: enable Allow GPU in the editor".into());
        }
        let limits = device.limits();
        for shape in &plan.resources {
            let bytes = u64::from(shape.words()).div_ceil(4) * 16;
            if bytes > limits.max_buffer_size || bytes > limits.max_storage_buffer_binding_size {
                return Err("Buffer too large for this device: reduce the simulation size".into());
            }
        }
        if plan.stages.iter().any(|s| {
            s.groups
                .iter()
                .any(|&n| n > limits.max_compute_workgroups_per_dimension)
        }) {
            return Err("Dispatch too large for this device: reduce the simulation size".into());
        }
        let mut engine = ComputeEngine::new(device.clone(), queue.clone());
        let kernels: Vec<_> = plan.stages.iter().map(|s| s.kernel.clone()).collect();
        let errors = checked(device, || engine.set_kernels(&kernels))?;
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            engine,
            plan,
            flight: None,
            #[cfg(test)]
            timestamps: None,
        })
    }

    fn submit(&mut self, ticket: Ticket, state: &State) -> Result<(), String> {
        if self.flight.is_some()
            || self.plan.revision != ticket.revision
            || state.tick() != ticket.step
        {
            return Err("Stale simulation request: restart the preview".into());
        }
        // A failed admission never reaches run(). A failed dispatch poisons all outputs.
        self.engine.clear();
        let engine = &mut self.engine;
        let owner = OWNER;
        for (index, shape) in self.plan.resources.iter().enumerate() {
            engine.submit(
                owner,
                GpuCommand::Buffer {
                    name: slot(index),
                    words: shape.words(),
                },
            )?;
        }
        for (index, data) in self.plan.uploads(state)? {
            engine.submit(
                owner,
                GpuCommand::Write {
                    buffer: slot(index),
                    offset: 0,
                    data,
                },
            )?;
        }
        for stage in &self.plan.stages {
            let schema = &stage.kernel.schema;
            let bindings = schema
                .bindings
                .iter()
                .zip(stage.inputs.iter().chain([&stage.output]))
                .map(|(binding, index)| (binding.name.clone(), slot(*index)))
                .collect();
            engine
                .submit(
                    owner,
                    GpuCommand::Dispatch {
                        kernel: schema.name.clone(),
                        groups: stage.groups,
                        bindings,
                    },
                )
                .map_err(|e| format!("Node {}: {e}", stage.node))?;
        }
        for &index in &self.plan.readbacks {
            engine.submit(
                owner,
                GpuCommand::Read {
                    buffer: slot(index),
                    offset: 0,
                    words: self.plan.resources[index].words(),
                    tag: slot(index),
                    as_type: ReadAs::U32,
                },
            )?;
        }

        let dispatched = engine.dispatched();
        #[cfg(test)]
        let timestamps = self.timestamps.as_ref();
        #[cfg(not(test))]
        let timestamps = None;
        let result = checked(&self.device, || engine.run_measured(timestamps));
        let completed = Arc::new(AtomicBool::new(false));
        let signal = completed.clone();
        self.queue
            .on_submitted_work_done(move || signal.store(true, Ordering::Release));
        let (reports, failure) = match result {
            Err(e) => (vec![], Some(e)),
            Ok(reports) => {
                let incomplete = engine.queued() != 0
                    || engine.dispatched() - dispatched != self.plan.budget.invocations;
                (
                    reports,
                    incomplete.then(|| "Incomplete dispatch: reduce simulation work".to_owned()),
                )
            }
        };
        self.flight = Some(Flight {
            ticket,
            completed,
            reports,
            failure,
        });
        Ok(())
    }

    fn poll(&mut self) -> Option<Reply> {
        let flight = self.flight.as_mut()?;
        // A cancelled generation still owns its full reservation until both signals arrive.
        let _ = self.device.poll(wgpu::PollType::Poll);
        flight.reports.extend(self.engine.collect());
        if !flight.completed.load(Ordering::Acquire) || self.engine.pending_reads() != 0 {
            return None;
        }
        let flight = self.flight.take()?;
        self.engine.clear();
        let result = match flight.failure {
            Some(e) => Err(e),
            None => decode(&self.plan, flight.reports),
        };
        Some(Reply {
            ticket: flight.ticket,
            result,
        })
    }
}

fn decode(plan: &Plan, reports: Vec<Report>) -> Result<Vec<Vec<u32>>, String> {
    let mut outputs: Vec<_> = plan.readbacks.iter().map(|_| None).collect();
    for report in reports {
        match report {
            Report::Error { message, .. } => return Err(message),
            Report::Read {
                plugin,
                tag,
                buffer,
                offset: 0,
                as_type: ReadAs::U32,
                words,
            } if plugin == OWNER && tag == buffer => {
                if let Some(pos) = plan.readbacks.iter().position(|&i| slot(i) == buffer)
                    && outputs[pos].is_none()
                    && words.len() == plan.resources[plan.readbacks[pos]].words() as usize
                {
                    outputs[pos] = Some(words);
                    continue;
                }
                return Err("Wrong simulation readback: restart the preview".into());
            }
            _ => return Err("Unexpected simulation report: restart the preview".into()),
        }
    }
    outputs
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "Missing simulation result: restart the preview".into())
}

const OWNER: &str = "simulation";

pub(super) fn register(render: &mut SubApp, link: Link) {
    use bevy::render::{Render, RenderSystems};
    render
        .insert_resource(link)
        .add_systems(Render, drive.in_set(RenderSystems::PrepareBindGroups));
}

fn drive(
    link: Res<Link>,
    device: Res<bevy::render::renderer::RenderDevice>,
    queue: Res<bevy::render::renderer::RenderQueue>,
    mut cache: Local<Option<Batch>>,
) {
    drive_batch(&link, device.wgpu_device(), &queue, &mut cache);
}

fn drive_batch(link: &Link, device: &wgpu::Device, queue: &wgpu::Queue, cache: &mut Option<Batch>) {
    if let Some(batch) = cache.as_mut() {
        let changed = &batch.device != device;
        if changed {
            link.0.lock().unwrap().device_changed();
        }
        if let Some(reply) = batch.poll()
            && !changed
        {
            link.0.lock().unwrap().finish(reply);
        }
        if batch.flight.is_some() {
            return;
        }
        if changed || !link.0.lock().unwrap().enabled {
            *cache = None;
        }
    }
    let request = link.0.lock().unwrap().request.take();
    let Some(Request {
        ticket,
        plan,
        state,
    }) = request
    else {
        return;
    };
    if cache
        .as_ref()
        .is_none_or(|batch| batch.plan.revision != ticket.revision)
    {
        *cache = None;
        match Batch::compile(device, queue, plan) {
            Ok(batch) => *cache = Some(batch),
            Err(error) => {
                link.0.lock().unwrap().finish(Reply {
                    ticket,
                    result: Err(error),
                });
                return;
            }
        }
    }
    // A cancellation during submit can only leave a private old batch in flight.
    if link.0.lock().unwrap().active.as_ref() != Some(&ticket) {
        return;
    }
    if let Err(error) = cache.as_mut().unwrap().submit(ticket.clone(), &state) {
        link.0.lock().unwrap().finish(Reply {
            ticket,
            result: Err(error),
        });
        *cache = None;
    }
}

#[cfg(test)]
mod tests;

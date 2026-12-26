//! CPAL is only touched by this worker after the two consent gestures.

use super::meter::{Meter, Port};
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{sync::Arc, thread, time::Duration};

#[derive(Default)]
pub struct DeviceInput(Option<thread::JoinHandle<()>>);

impl DeviceInput {
    pub fn start(&mut self, port: Arc<Port>) -> bool {
        if self.0.as_ref().is_some_and(|worker| !worker.is_finished()) {
            return false;
        }
        self.0 = thread::Builder::new()
            .name("mic meter".into())
            .spawn(move || {
                run(&port);
                port.close();
            })
            .ok();
        self.0.is_some()
    }

    pub fn stop(&self) {
        if let Some(worker) = &self.0 {
            worker.thread().unpark();
        }
    }
}

fn run(port: &Arc<Port>) -> Option<()> {
    if port.closed() {
        return None;
    }
    #[cfg(target_os = "linux")]
    let backend = cpal::HostId::Alsa;
    #[cfg(windows)]
    let backend = cpal::HostId::Wasapi;
    let host = cpal::host_from_id(backend).ok()?;
    let device = host.default_input_device()?;
    let id = device.id().ok()?;
    let format = device.default_input_config().ok()?;
    let config = format.config();
    let meter = Meter::new(config.sample_rate, config.channels)?;
    if port.closed() {
        return None;
    }
    let stream = match format.sample_format() {
        SampleFormat::I8 => build::<i8>,
        SampleFormat::I16 => build::<i16>,
        SampleFormat::I24 => build::<cpal::I24>,
        SampleFormat::I32 => build::<i32>,
        SampleFormat::I64 => build::<i64>,
        SampleFormat::U8 => build::<u8>,
        SampleFormat::U16 => build::<u16>,
        SampleFormat::U24 => build::<cpal::U24>,
        SampleFormat::U32 => build::<u32>,
        SampleFormat::U64 => build::<u64>,
        SampleFormat::F32 => build::<f32>,
        SampleFormat::F64 => build::<f64>,
        _ => return None,
    }(&device, &config, meter, port)?;
    if port.closed() {
        return None;
    }
    stream.play().ok()?;
    while !port.closed() && port.check_foreground() {
        if host
            .default_input_device()
            .and_then(|device| device.id().ok())
            .as_ref()
            != Some(&id)
        {
            break;
        }
        thread::park_timeout(Duration::from_millis(250));
    }
    port.close();
    Some(())
}

fn build<T: SizedSample>(
    device: &Device,
    config: &StreamConfig,
    mut meter: Meter,
    port: &Arc<Port>,
) -> Option<Stream>
where
    f32: FromSample<T>,
{
    let samples = port.clone();
    let errors = port.clone();
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data, _| meter.feed(data, &samples, f32::from_sample),
            move |_| errors.close(),
            Some(Duration::from_secs(1)),
        )
        .ok()
}

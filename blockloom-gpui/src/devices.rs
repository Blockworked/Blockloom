//! DevicesPanel owns the selection. The backend owns the build and install.
mod mirror;
mod panel;

use crate::{Editor, backend::Command};
use blockloom_core::android::{self, Device, EmulatorStatus, Logcat};
use gpui::{AppContext, Context, Entity, ScrollHandle, Task, Window};
use serde_json::{Value, json};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};

pub(super) struct Reply {
    pub token: u64,
    pub result: Result<Value, String>,
}

impl Reply {
    pub fn scan(token: u64) -> Self {
        let result =
            android::device_status().map(|devices| json!([devices, android::emulator_status()]));
        Self { token, result }
    }
}

enum Work {
    Scan,
    Start(String),
    Stop,
    Manage,
    Deploy,
    Poll,
    Cancel,
    Log(String),
}

struct Build {
    serial: String,
    id: Option<u64>,
    cancel: bool,
    sent: bool,
}

#[derive(Default)]
pub(super) struct Devices {
    timer: Option<Task<()>>,
    pending: Option<(u64, Work)>,
    scanned: bool,
    last_scan: Option<Instant>,
    devices: Vec<Device>,
    emulator: Option<EmulatorStatus>,
    serial: String,
    boot: Option<(String, Instant)>,
    windowed: bool,
    form: Option<panel::Form>,
    build: Option<Build>,
    message: String,
    error: String,
    scan_error: String,
    watching: bool,
    mirror: Option<Entity<mirror::Mirror>>,
    log_device: Option<String>,
    logging: bool,
    last_log: Option<Instant>,
    lines: Vec<String>,
    log_scroll: ScrollHandle,
}

impl Devices {
    fn select(&mut self, serial: String) {
        if self.serial == serial {
            return;
        }
        self.serial = serial;
        self.log_device = None;
        self.logging = false;
        self.lines.clear();
        self.watching = false;
        self.message.clear();
        self.error.clear();
    }

    fn selected(&self) -> Option<&Device> {
        self.devices
            .iter()
            .find(|d| !self.serial.is_empty() && d.serial == self.serial)
    }

    fn booting(&self, d: &Device) -> bool {
        d.emulator
            && self.emulator.as_ref().is_some_and(|status| {
                status
                    .avds
                    .iter()
                    .any(|a| a.serial == d.serial && !a.booted)
            })
    }

    fn ready(&self) -> bool {
        self.selected()
            .is_some_and(|d| d.state == "device" && !self.booting(d))
    }

    fn locked(&self) -> bool {
        self.build.is_some()
            || matches!(
                self.pending,
                Some((_, Work::Start(_) | Work::Stop | Work::Manage))
            )
    }

    fn accept_scan(&mut self, devices: Vec<Device>, emulator: EmulatorStatus) {
        self.scan_error.clear();
        self.devices = devices;
        if self.selected().is_none() {
            let mut online = self.devices.iter().filter(|d| d.state == "device");
            let only = online.next().filter(|_| online.next().is_none());
            self.select(only.map(|d| d.serial.clone()).unwrap_or_default());
        }
        if let Some((name, since)) = self.boot.take() {
            let avd = emulator.avds.iter().find(|a| a.name == name);
            if let Some(a) = avd.filter(|a| !a.serial.is_empty()) {
                self.select(a.serial.clone());
            }
            if let Some(a) = avd.filter(|a| !a.failure.is_empty()) {
                self.error = a.failure.clone();
            } else if !avd.is_some_and(|a| a.booted) {
                if since.elapsed() > Duration::from_secs(android::BOOT_WAIT_SECS) {
                    self.error =
                        format!("{name} did not finish starting. Check the emulator and retry.");
                } else {
                    self.boot = Some((name, since));
                }
            }
        }
        self.emulator = Some(emulator);
        if !self.ready() {
            self.logging = false;
            self.watching = false;
        }
    }

    fn request(
        &mut self,
        tx: &Sender<Command>,
        work: Work,
        command: &'static str,
        mut args: Value,
    ) {
        if self.pending.is_some() {
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        args["_devices"] = id.into();
        if tx.send((command, args)).is_err() {
            self.error = "The editor stopped. Reopen Blockloom.".into();
            self.build = None;
            return;
        }
        self.pending = Some((id, work));
    }

    fn scan(&mut self, tx: &Sender<Command>) {
        if self.pending.is_some() || self.locked() {
            return;
        }
        self.scanned = true;
        self.last_scan = Some(Instant::now());
        self.request(tx, Work::Scan, "scan_devices", json!({}));
    }

    fn tick(&mut self, tx: &Sender<Command>) {
        if self.pending.is_some() {
            return;
        }
        if let Some(job) = &mut self.build {
            let Some(id) = job.id else { return };
            if job.cancel && !job.sent {
                job.sent = true;
                self.request(tx, Work::Cancel, "cancel_build_job", json!({"id":id}));
            } else {
                self.request(tx, Work::Poll, "build_job_status", json!({"id":id}));
            }
        } else if self.scanned
            && self.form.is_none()
            && self
                .last_scan
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(4))
        {
            self.scan(tx);
        } else if self.logging
            && self.ready()
            && self.log_device.as_ref() == Some(&self.serial)
            && self
                .last_log
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.last_log = Some(Instant::now());
            self.request(
                tx,
                Work::Log(self.serial.clone()),
                "android_logcat_tail",
                json!({"device":self.serial}),
            );
        }
    }

    fn deploy(&mut self, state: &Value, tx: &Sender<Command>) {
        if !self.ready() || self.pending.is_some() || self.locked() || state["project"].is_null() {
            return;
        }
        let target = match self.selected().unwrap().build_target() {
            Ok(target) => target,
            Err(error) => {
                self.error = error.into();
                return;
            }
        };
        let path = state["default_build_location"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| state["default_project_location"].as_str())
            .unwrap_or_default();
        self.build = Some(Build {
            serial: self.serial.clone(),
            id: None,
            cancel: false,
            sent: false,
        });
        self.error.clear();
        self.message = "Preparing build…".into();
        self.lines.clear();
        self.logging = false;
        self.log_device = Some(self.serial.clone());
        self.request(
            tx,
            Work::Deploy,
            "start_build_game",
            json!({"device":self.serial,"target":target,"path":path,"fast":false,"hdr":false}),
        );
    }

    fn status(&mut self, status: Value) -> Result<(), String> {
        let Some(job) = &mut self.build else {
            return Ok(());
        };
        let id = status["id"]
            .as_u64()
            .ok_or("Missing build ID. Check the build log.")?;
        if job.id.is_some_and(|expected| id != expected) {
            return Ok(());
        }
        job.id = Some(id);
        self.message.clear();
        match status["state"].as_str() {
            Some("running") => {
                let step = status["step"].as_str().unwrap_or("Building");
                let detail = status["detail"].as_str().unwrap_or("");
                self.message = format!("{step}\n{detail}").trim().to_owned();
                return Ok(());
            }
            Some("complete") if status["device"] == job.serial && self.serial == job.serial => {
                self.message = format!("Running on {}", job.serial);
                self.logging = true;
                self.last_log = None;
            }
            Some("cancelled") => self.message = "Deployment cancelled.".into(),
            _ => {
                self.error = status["error"]
                    .as_str()
                    .unwrap_or("Deployment failed. Check the build log.")
                    .into()
            }
        }
        self.build = None;
        Ok(())
    }

    fn apply(&mut self, work: &Work, value: Value) -> Result<(), String> {
        match work {
            Work::Scan => {
                let (devices, emulator) =
                    serde_json::from_value(value).map_err(|e| e.to_string())?;
                self.accept_scan(devices, emulator);
            }
            Work::Start(name) => {
                if let Some(serial) = value["serial"].as_str().filter(|s| !s.is_empty()) {
                    self.select(serial.into());
                }
                self.boot = Some((name.clone(), Instant::now()));
                self.last_scan = None;
            }
            Work::Stop => {
                if value == self.serial {
                    self.select(String::new());
                }
                if let Some((name, _)) = &self.boot
                    && self.emulator.as_ref().is_some_and(|s| {
                        s.avds.iter().any(|a| a.name == *name && value == a.serial)
                    })
                {
                    self.boot = None;
                }
                self.last_scan = None;
            }
            Work::Manage => {
                self.form = None;
                self.last_scan = None;
            }
            Work::Deploy | Work::Poll => self.status(value)?,
            Work::Cancel => {}
            Work::Log(_) => {
                let log: Logcat = serde_json::from_value(value).map_err(|e| e.to_string())?;
                if !log.panics.is_empty() {
                    self.error = "Native crash reported in device log.".into();
                }
                if !log.lines.is_empty() || !log.panics.is_empty() {
                    self.lines.extend(log.lines);
                    self.lines.extend(log.panics);
                    self.lines.drain(..self.lines.len().saturating_sub(200));
                    self.log_scroll.scroll_to_bottom();
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, reply: Reply) {
        if !self.pending.as_ref().is_some_and(|p| p.0 == reply.token) {
            return;
        }
        let (_, work) = self.pending.take().unwrap();
        if let Work::Log(serial) = &work
            && (!self.logging || self.log_device.as_ref() != Some(serial) || *serial != self.serial)
        {
            return;
        }
        if let Err(e) = reply.result.and_then(|v| self.apply(&work, v)) {
            match work {
                Work::Scan => {
                    self.scan_error = e;
                    self.devices.clear();
                    self.emulator = None;
                    self.watching = false;
                    self.logging = false;
                    return;
                }
                Work::Deploy | Work::Poll => {
                    self.build = None;
                    self.message.clear();
                }
                Work::Cancel => {
                    if let Some(job) = &mut self.build {
                        job.cancel = false;
                        job.sent = false;
                    }
                }
                Work::Log(_) => self.logging = false,
                _ => {}
            }
            self.error = e;
        }
    }
}

impl Editor {
    pub(super) fn device_reply(&mut self, reply: Reply, _: &mut Context<Self>) {
        self.devices.receive(reply);
    }

    pub(super) fn sync_devices(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let d = &mut self.devices;
        if !visible {
            d.timer = None;
            d.mirror = None;
            return;
        }
        if d.timer.is_none() {
            d.last_scan = None;
            d.tick(&self.commands);
            d.timer = Some(cx.spawn(async move |editor, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if editor
                        .update(cx, |editor, _| editor.devices.tick(&editor.commands))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        if d.watching && d.ready() && !d.locked() {
            if d.mirror.is_none() {
                d.mirror = Some(cx.new(|cx| mirror::Mirror::new(&d.serial, window, cx)));
            }
        } else {
            d.mirror = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use android::EmulatorState;
    use std::sync::mpsc::channel;

    fn device(serial: &str, state: &str) -> Device {
        Device {
            serial: serial.into(),
            state: state.into(),
            emulator: serial.starts_with("emulator-"),
            abis: vec![
                if serial.starts_with("emulator-") {
                    "x86_64"
                } else {
                    "arm64-v8a"
                }
                .into(),
            ],
            api_level: 35,
            page_size: 4096,
        }
    }

    fn status(booted: bool) -> EmulatorStatus {
        EmulatorStatus {
            available: true,
            default_image: true,
            page_image: false,
            detail: String::new(),
            acceleration: None,
            avds: vec![EmulatorState {
                name: "Virtual".into(),
                serial: "emulator-1".into(),
                booted,
                failure: String::new(),
            }],
        }
    }

    fn reply(request: &Value, data: Value) -> Reply {
        Reply {
            token: request["_devices"].as_u64().unwrap(),
            result: Ok(data),
        }
    }

    #[test]
    fn polling_is_opt_in_and_a_pending_scan_never_stacks() {
        let (tx, rx) = channel();
        let mut d = Devices::default();
        d.tick(&tx);
        assert!(rx.try_recv().is_err());
        d.scan(&tx);
        let (cmd, request) = rx.try_recv().unwrap();
        assert_eq!(cmd, "scan_devices");
        d.scan(&tx);
        assert!(rx.try_recv().is_err());
        d.receive(Reply {
            token: 0,
            result: Err("old project".into()),
        });
        assert!(d.pending.is_some());
        assert!(d.scan_error.is_empty());
        d.receive(reply(
            &request,
            json!([[device("phone", "device")], status(true)]),
        ));
        assert_eq!(d.serial, "phone");
        assert!(d.ready());
    }

    #[test]
    fn disconnected_unauthorized_or_booting_devices_cannot_deploy() {
        let (tx, rx) = channel();
        let mut d = Devices::default();
        let devices = vec![
            device("phone", "unauthorized"),
            device("emulator-1", "device"),
        ];
        d.accept_scan(devices.clone(), status(false));
        assert_eq!(d.serial, "emulator-1");
        assert!(!d.ready());
        d.deploy(&json!({"project":{}}), &tx);
        d.select("phone".into());
        d.deploy(&json!({"project":{}}), &tx);
        assert!(rx.try_recv().is_err());
        d.boot = Some(("Virtual".into(), Instant::now()));
        d.accept_scan(devices, status(true));
        assert_eq!(d.serial, "emulator-1");
        assert!(d.ready());
        assert!(d.boot.is_none());
        d.watching = true;
        d.accept_scan(vec![], status(true));
        assert!(!d.watching && !d.ready());
    }

    #[test]
    fn deployment_pins_its_device_and_queues_cancel_before_job_id() {
        let mut d = Devices::default();
        let (tx, rx) = channel();
        let state = json!({"project":{},"default_project_location":"/projects","default_build_location":"/build"});
        d.accept_scan(
            vec![device("phone", "device"), device("emulator-1", "device")],
            status(true),
        );
        assert!(d.serial.is_empty());
        d.select("emulator-1".into());
        d.deploy(&state, &tx);
        let (cmd, params) = rx.try_recv().unwrap();
        assert_eq!(cmd, "start_build_game");
        assert_eq!(params["target"], android::EMULATOR_TRIPLE);
        assert_eq!(params["device"], "emulator-1");
        assert_eq!(params["path"], "/build");
        d.build.as_mut().unwrap().cancel = true;
        d.tick(&tx);
        assert!(rx.try_recv().is_err());
        d.receive(reply(&params, json!({"id":8,"state":"running"})));
        d.tick(&tx);
        let (cmd, cancel) = rx.try_recv().unwrap();
        assert_eq!(cmd, "cancel_build_job");
        assert_eq!(cancel["id"], 8);
        d.receive(reply(&cancel, Value::Null));
        d.tick(&tx);
        let (cmd, poll) = rx.try_recv().unwrap();
        assert_eq!(cmd, "build_job_status");
        d.receive(reply(&poll, json!({"id":8,"state":"cancelled"})));
        assert!(!d.locked() && !d.logging);
    }

    #[test]
    fn deploy_success_polls_only_its_own_log_and_bounds_lines() {
        let (tx, rx) = channel();
        let mut d = Devices::default();
        d.accept_scan(vec![device("phone", "device")], status(true));
        d.deploy(
            &json!({"project":{},"default_project_location":"/projects"}),
            &tx,
        );
        let (_, params) = rx.try_recv().unwrap();
        assert_eq!(params["target"], android::ARM64_TRIPLE);
        assert_eq!(params["path"], "/projects");
        d.receive(reply(
            &params,
            json!({"id":5,"state":"complete","device":"phone"}),
        ));
        d.tick(&tx);
        let (cmd, request) = rx.try_recv().unwrap();
        assert_eq!(cmd, "android_logcat_tail");
        assert_eq!(request["device"], "phone");
        d.receive(reply(
            &request,
            json!({"lines":vec!["entry";300],"panics":["panic"]}),
        ));
        assert_eq!(d.lines.len(), 200);
        assert_eq!(d.lines.last().unwrap(), "panic");
        assert!(!d.error.is_empty());
        d.last_log = None;
        d.tick(&tx);
        let (_, request) = rx.try_recv().unwrap();
        d.select("other".into());
        d.receive(reply(&request, json!({"lines":["stale"],"panics":[]})));
        assert!(d.lines.is_empty() && !d.logging);
    }
}

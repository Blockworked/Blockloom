//! Build jobs run in the existing backend. Each dialog owns its requests and output.
use crate::{Editor, backend::Command, frame};
use blockloom_core::{android, build::TargetStatus, script};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Check, Combo, Control, Field};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};

pub(super) struct Reply {
    pub token: u64,
    pub result: Result<Value, String>,
}
pub(super) struct Dismiss;
type Input = Entity<StitchControl>;

#[derive(Clone, Copy, PartialEq)]
enum Request {
    Targets,
    Keyring,
    Forget,
    CreateKey,
    SaveKey,
    SaveRelease,
    Start,
    Poll,
    Cancel,
}

enum Delivery {
    Find,
    Install(String),
    Prepare,
    Check,
    Capture(String),
    Crash(PathBuf),
}

#[derive(Default)]
struct Job {
    id: Option<u64>,
    cancelling: bool,
    cancel_sent: bool,
    step: String,
    detail: String,
}

#[derive(serde::Deserialize)]
struct Output {
    dir: PathBuf,
    binary: PathBuf,
    archive: PathBuf,
    #[serde(default)]
    application_id: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    play: Option<android::play::Summary>,
    #[serde(default)]
    warnings: Vec<String>,
}

impl Job {
    fn next(&mut self) -> Option<Request> {
        self.id?;
        if self.cancelling && !self.cancel_sent {
            self.cancel_sent = true;
            Some(Request::Cancel)
        } else {
            Some(Request::Poll)
        }
    }

    fn accept(&mut self, status: Value) -> Result<Option<Output>, String> {
        let id = status["id"].as_u64().ok_or("The build has no job ID.")?;
        if self.id.is_some_and(|expected| expected != id) {
            return Err("The build status belongs to another job.".into());
        }
        self.id = Some(id);
        match status["state"].as_str() {
            Some("running") => {
                self.step = status["step"].as_str().unwrap_or("Building").to_owned();
                self.detail = status["detail"].as_str().unwrap_or_default().to_owned();
                Ok(None)
            }
            Some("complete") => serde_json::from_value(status["built"].clone())
                .map(Some)
                .map_err(|e| format!("Could not read the build output. {e}")),
            Some("cancelled") => Err("Build cancelled.".into()),
            _ => Err(status["error"]
                .as_str()
                .unwrap_or("The build failed. Check the run log.")
                .into()),
        }
    }
}

fn options(target: &TargetStatus, path: &str, fast: bool, hdr: bool) -> Option<Value> {
    let path = path.trim();
    if !buildable(target) || path.is_empty() {
        return None;
    }
    let mut args = json!({
        "target": target.triple, "path": path, "fast": fast && target.fast_ready,
        "hdr": hdr && !android::is_android(&target.triple) && !script::is_web(&target.triple)
    });
    if !target.ready {
        // Whether blocks can be compiled is known once the platform is here.
        args["addPlatform"] = true.into();
        args["fast"] = Value::Null;
    }
    Some(args)
}

fn room_options(target: &TargetStatus, path: &str) -> Option<Value> {
    if !target.ready || !target.host {
        return None;
    }
    options(target, path, false, false)
}

fn visible_targets(mut targets: Vec<TargetStatus>, checkpoint: bool) -> Vec<TargetStatus> {
    if checkpoint {
        targets.retain(|t| t.host && t.ready);
    }
    targets
}

/// Ready, or one download away from it.
fn buildable(target: &TargetStatus) -> bool {
    target.ready || target.download_mib.is_some()
}

struct Signing {
    description: String,
    store: Input,
    key: Input,
    remember: Input,
    status: Option<android::KeyringStatus>,
}

struct Release {
    id: Input,
    code: Input,
    name: Input,
    editing: bool,
    saving: Option<android::AndroidSettings>,
}

fn release_settings(
    current: &android::AndroidSettings,
    id: &str,
    code: &str,
    name: &str,
) -> Result<android::AndroidSettings, String> {
    let release = android::AndroidSettings {
        application_id: id.trim().into(),
        version_code: code.trim().parse().unwrap_or(0),
        version_name: name.trim().into(),
        ..current.clone()
    };
    android::play::check_release(&release)?;
    if release.version_name.is_empty() {
        return Err("Missing version name: enter a version such as 1.0.0".into());
    }
    Ok(release)
}

impl Signing {
    fn take_passwords(&self, args: &mut Value, cx: &mut App) {
        for (input, name) in [(&self.store, "storePass"), (&self.key, "keyPass")] {
            args[name] = input.read(cx).text().unwrap_or_default().into();
            input.update(cx, |c, cx| c.set_text("", cx));
        }
        self.remember.update(cx, |control, cx| {
            if let Control::Check(c) = &mut control.control {
                let remember = std::mem::take(&mut c.checked);
                args["rememberPasswords"] =
                    (remember && self.status.as_ref().is_some_and(|s| s.available)).into();
                cx.notify();
            }
        });
    }
}

pub(super) struct BuildForm {
    kit: Rc<Kit>,
    commands: Sender<Command>,
    pending: Option<(u64, Request)>,
    targets: Vec<TargetStatus>,
    index: usize,
    platform: Input,
    folder: Input,
    fast: Input,
    hdr: Input,
    dedicated: Input,
    multiplayer: bool,
    checkpoint: bool,
    play: Input,
    play_x64: Input,
    play_asset_packs: Input,
    new_key: Input,
    new_alias: Input,
    new_password: Input,
    new_confirm: Input,
    new_remember: Input,
    android: android::AndroidSettings,
    release: Release,
    signing: Option<Signing>,
    job: Option<Job>,
    poll: Option<Task<()>>,
    output: Option<Output>,
    devices: Vec<android::Device>,
    testing: bool,
    device_note: String,
    error: String,
}

impl EventEmitter<Dismiss> for BuildForm {}

impl BuildForm {
    pub(super) fn new(
        editor: &Editor,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kit = editor.kit.clone();
        let mut input = |spec, name: &str, w: f64, h: f64| {
            cx.new(|cx| {
                let mut c = StitchControl::new(spec, kit.clone(), window, cx);
                c.size = Some((w, h));
                c.set_accessible_name(Some(name.into()), cx);
                c
            })
        };
        let platform = input(
            Control::Combo(Combo {
                placeholder_text: "Loading platforms…".into(),
                current_index: usize::MAX,
                ..Default::default()
            }),
            "Platform",
            width,
            34.,
        );
        let field = |text: &str, password| {
            Control::Field(Field {
                enabled: true,
                text: text.into(),
                password,
                ..Default::default()
            })
        };
        let state = &editor.state;
        let path = state["default_build_location"]
            .as_str()
            .filter(|p| !p.is_empty())
            .or_else(|| state["default_project_location"].as_str())
            .unwrap_or_default();
        let folder = input(field(path, false), "Output folder", width - 104., 34.);
        let check = |text: &str| {
            Control::Check(Check {
                text: text.into(),
                enabled: true,
                ..Default::default()
            })
        };
        let fast = input(
            check("Compile blocks for maximum speed"),
            "Compile blocks",
            width,
            24.,
        );
        let hdr = input(check("HDR rendering and output"), "HDR", width, 24.);
        let dedicated = input(
            check("Build a dedicated server"),
            "Dedicated server",
            width,
            24.,
        );
        let play = input(
            check("Google Play App Bundle (.aab)"),
            "Google Play App Bundle",
            width,
            24.,
        );
        let play_asset_packs = input(
            check("Install art and audio in Play asset packs"),
            "Play asset packs",
            width,
            24.,
        );
        let play_x64 = input(
            check("Include x86_64 for emulator testing"),
            "Include x86_64",
            width,
            24.,
        );
        let android: android::AndroidSettings =
            serde_json::from_value(state["project"]["android"].clone()).unwrap_or_default();
        let half = (width - 8.) / 2.;
        let release = Release {
            id: input(
                field(&android.application_id, false),
                "Application ID",
                width,
                34.,
            ),
            code: input(
                field(&android.version_code_or_default().to_string(), false),
                "Version code",
                half,
                34.,
            ),
            name: input(
                field(&android.version_name_or_default(), false),
                "Version name",
                half,
                34.,
            ),
            editing: android::play::check_release(&android).is_err(),
            saving: None,
        };
        let new_key = input(field("", false), "New keystore file", width - 104., 34.);
        let new_alias = input(field("upload", false), "Upload key alias", width, 34.);
        let new_password = input(field("", true), "New password", width, 34.);
        let new_remember = input(
            check("Remember passwords in the system keyring"),
            "Remember passwords",
            width,
            24.,
        );
        let new_confirm = input(field("", true), "Confirm password", width, 34.);
        let signing = state["project"]["android"]["keystore"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|path| Signing {
                description: format!(
                    "{} ({})",
                    path,
                    state["project"]["android"]["key_alias"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("no alias set")
                ),
                store: input(field("", true), "Keystore password", width, 34.),
                key: input(field("", true), "Key password", width, 34.),
                remember: input(
                    check("Remember passwords in the system keyring"),
                    "Remember passwords",
                    width,
                    24.,
                ),
                status: None,
            });
        cx.subscribe(&dedicated, |_, _, _: &ControlEvent, cx| cx.notify())
            .detach();
        cx.subscribe(&play, |_, _, _: &ControlEvent, cx| cx.notify())
            .detach();
        cx.subscribe(&platform, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Selected(i) = event
                && !this.busy()
            {
                this.select(*i, cx);
            }
        })
        .detach();
        cx.subscribe(&folder, |this, _, event: &ControlEvent, cx| match event {
            ControlEvent::Accepted => this.submit(cx),
            ControlEvent::Edited(_) => cx.notify(),
            _ => {}
        })
        .detach();
        let mut form = Self {
            kit,
            commands: editor.commands.clone(),
            pending: None,
            targets: vec![],
            index: 0,
            platform,
            folder,
            fast,
            hdr,
            dedicated,
            multiplayer: state["project"]["multiplayer"]["enabled"] == true,
            checkpoint: !state["project"]["checkpoint"].is_null(),
            play,
            play_x64,
            play_asset_packs,
            new_key,
            new_alias,
            new_password,
            new_confirm,
            new_remember,
            android,
            release,
            signing,
            job: None,
            poll: None,
            output: None,
            devices: Vec::new(),
            testing: false,
            device_note: String::new(),
            error: String::new(),
        };
        form.send(Request::Targets, json!({}));
        form
    }

    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
            || self.testing
            || matches!(
                self.pending,
                Some((
                    _,
                    Request::CreateKey | Request::SaveKey | Request::SaveRelease
                ))
            )
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(t) = self.targets.get(index) else {
            return;
        };
        self.index = index;
        self.error.clear();
        self.platform.update(cx, |field, cx| {
            if let Control::Combo(c) = &mut field.control {
                c.model = self
                    .targets
                    .iter()
                    .map(|t| {
                        format!(
                            "{}{}",
                            t.label,
                            if !buildable(t) {
                                " (unavailable)"
                            } else if !t.ready {
                                " (download needed)"
                            } else if t.host {
                                " (this machine)"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect();
                c.current_index = index;
                c.enabled = true;
            }
            cx.notify();
        });
        let desktop = !android::is_android(&t.triple) && !script::is_web(&t.triple);
        for (input, enabled, checked) in [
            (&self.play, t.triple == android::ARM64_TRIPLE, false),
            (&self.dedicated, t.host && self.multiplayer, false),
            (&self.fast, t.fast_ready, t.fast_ready),
            (&self.hdr, desktop, t.hdr),
        ] {
            input.update(cx, |input, cx| {
                if let Control::Check(c) = &mut input.control {
                    c.enabled = enabled;
                    c.checked = enabled && checked;
                }
                cx.notify();
            });
        }
        if self.signing.is_some() && android::is_android(&t.triple) && self.pending.is_none() {
            self.send(Request::Keyring, json!({}));
        }
        cx.notify();
    }

    fn send(&mut self, request: Request, mut args: Value) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = match request {
            Request::Targets => "list_build_targets",
            Request::Keyring => "android_keyring_status",
            Request::Forget => "android_forget_passwords",
            Request::CreateKey => "android_create_keystore",
            Request::SaveKey | Request::SaveRelease => "set_android_settings",
            Request::Start => "start_build_game",
            Request::Poll => "build_job_status",
            Request::Cancel => "cancel_build_job",
        };
        args["_build"] = token.into();
        if self.commands.send((name, args)).is_ok() {
            self.pending = Some((token, request));
        } else {
            self.error = "The editor stopped. Reopen Blockloom.".into();
            self.job = None;
        }
    }

    fn args(&self, cx: &App) -> Option<Value> {
        let target = self.targets.get(self.index)?;
        let path = self.folder.read(cx).text()?;
        if self.checkpoint {
            return room_options(target, &path);
        }
        let checked =
            |field: &Input| matches!(&field.read(cx).control, Control::Check(c) if c.checked);
        let mut args = options(target, &path, checked(&self.fast), checked(&self.hdr))?;
        if target.host && self.multiplayer && checked(&self.dedicated) {
            args["dedicated"] = true.into();
            args["hdr"] = false.into();
        }
        if target.triple == android::ARM64_TRIPLE && checked(&self.play) {
            if self.release.editing {
                return None;
            }
            self.signing.as_ref()?;
            android::play::check_settings(&self.android, &target.triple).ok()?;
            args["playBundle"] = true.into();
            args["playX64"] = checked(&self.play_x64).into();
            args["playAssetPacks"] = checked(&self.play_asset_packs).into();
        }
        Some(args)
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.pending.is_some() {
            return;
        }
        let Some(mut args) = self.args(cx) else {
            return;
        };
        if android::is_android(&self.targets[self.index].triple)
            && let Some(signing) = &self.signing
        {
            signing.take_passwords(&mut args, cx);
        }
        self.error.clear();
        self.output = None;
        self.job = Some(Job {
            step: "Preparing build…".into(),
            ..Default::default()
        });
        self.send(Request::Start, args);
        cx.notify();
    }

    fn poll_job(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if let Some(job) = &mut self.job
            && let Some(req) = job.next()
        {
            let args = json!({"id":job.id});
            self.send(req, args);
            cx.notify();
        }
    }

    pub(super) fn receive(&mut self, reply: Reply, cx: &mut Context<Self>) {
        let Some((token, request)) = self.pending else {
            return;
        };
        if reply.token != token {
            return;
        }
        self.pending = None;
        match request {
            Request::Targets => {
                match reply.result.and_then(|v| {
                    serde_json::from_value::<Vec<TargetStatus>>(v)
                        .map(|list| visible_targets(list, self.checkpoint))
                        .map_err(|e| e.to_string())
                }) {
                    Ok(list) if !list.is_empty() => {
                        let chosen = self.targets.get(self.index).map(|t| t.triple.clone());
                        self.targets = list;
                        let at = self
                            .targets
                            .iter()
                            .position(|t| chosen.as_ref().map_or(t.ready, |c| *c == t.triple));
                        self.select(at.unwrap_or(0), cx);
                    }
                    Ok(_) if self.checkpoint => self.error = "No local player: install a matching desktop runtime before building this room.".into(),
                    Ok(_) => self.error = "No build platforms are available.".into(),
                    Err(e) => self.error = e,
                }
            }
            Request::Keyring => {
                if let Some(signing) = &mut self.signing {
                    signing.status = reply
                        .result
                        .ok()
                        .and_then(|v| serde_json::from_value(v).ok());
                }
            }
            Request::SaveRelease => {
                if let Some(release) = self.release.saving.take() {
                    match reply.result {
                        Ok(_) => {
                            self.android = release;
                            self.release.editing = false;
                        }
                        Err(error) => self.error = error,
                    }
                }
            }
            Request::CreateKey => match reply.result {
                Ok(_) => self.send(
                    Request::SaveKey,
                    json!({"keystore": self.new_key.read(cx).text(), "keyAlias": self.new_alias.read(cx).text()}),
                ),
                Err(error) => self.error = error,
            },
            Request::SaveKey => match reply.result {
                Ok(_) => {
                    let path = self.new_key.read(cx).text().unwrap_or_default();
                    let alias = self.new_alias.read(cx).text().unwrap_or_default();
                    self.android.keystore = path.clone();
                    self.android.key_alias = alias.clone();
                    for (field, label) in [
                        (&self.new_password, "Keystore password"),
                        (&self.new_confirm, "Key password"),
                    ] {
                        field.update(cx, |c, cx| c.set_accessible_name(Some(label.into()), cx));
                    }
                    self.signing = Some(Signing {
                        description: format!("{path} ({alias})"),
                        store: self.new_password.clone(),
                        key: self.new_confirm.clone(),
                        remember: self.new_remember.clone(),
                        status: None,
                    });
                    self.send(Request::Keyring, json!({}));
                }
                Err(error) => self.error = error,
            },
            Request::Forget => match reply.result {
                Ok(_) => self.send(Request::Keyring, json!({})),
                Err(error) => self.error = error,
            },
            Request::Cancel => {
                if let Err(e) = reply.result
                    && let Some(job) = &mut self.job
                {
                    job.cancel_sent = false;
                    job.cancelling = false;
                    self.error = e;
                }
                self.poll_job(cx);
            }
            Request::Start | Request::Poll => {
                let Some(job) = &mut self.job else { return };
                match reply.result.and_then(|v| job.accept(v)) {
                    Ok(None) if job.cancelling && !job.cancel_sent => self.poll_job(cx),
                    Ok(None) => {
                        self.poll = Some(cx.spawn(async move |form, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(500))
                                .await;
                            let _ = form.update(cx, |this, cx| this.poll_job(cx));
                        }));
                    }
                    Ok(Some(output)) => {
                        self.job = None;
                        self.output = Some(output);
                        self.error.clear();
                        self.downloaded(cx);
                    }
                    Err(error) => {
                        self.job = None;
                        self.error = error;
                    }
                }
            }
        }
        cx.notify();
    }

    /// A platform the build downloaded needs nothing the next time.
    fn downloaded(&mut self, cx: &mut Context<Self>) {
        if self.targets.get(self.index).is_some_and(|t| !t.ready) {
            self.send(Request::Targets, json!({}));
            cx.notify();
        }
    }

    fn choose_key(&mut self, cx: &mut Context<Self>) {
        let picker =
            cx.prompt_for_new_path(&blockloom_core::project::data_dir(), Some("upload.jks"));
        cx.spawn(async move |form, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                if this.pending.is_some() || this.busy() {
                    return;
                }
                match result {
                    Ok(Some(path)) => this.new_key.update(cx, |input, cx| {
                        input.set_text(&path.to_string_lossy(), cx);
                    }),
                    Err(error) => this.error = error,
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_release(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.busy() {
            return;
        }
        let text = |field: &Input| field.read(cx).text().unwrap_or_default();
        match release_settings(
            &self.android,
            &text(&self.release.id),
            &text(&self.release.code),
            &text(&self.release.name),
        ) {
            Ok(release) => {
                self.error.clear();
                self.send(
                    Request::SaveRelease,
                    json!({
                        "applicationId": release.application_id,
                        "versionCode": release.version_code,
                        "versionName": release.version_name,
                    }),
                );
                if self.pending.is_some() {
                    self.release.saving = Some(release);
                }
            }
            Err(error) => self.error = error,
        }
        cx.notify();
    }

    fn create_key(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.busy() {
            return;
        }
        let path = self.new_key.read(cx).text().unwrap_or_default();
        let alias = self.new_alias.read(cx).text().unwrap_or_default();
        let password = self.new_password.read(cx).text().unwrap_or_default();
        self.error =
            if !std::path::Path::new(&path).is_absolute() || std::path::Path::new(&path).exists() {
                "Choose a new keystore file outside the project.".into()
            } else if alias.trim().is_empty()
                || alias.trim() != alias
                || alias.starts_with('-')
                || ["androiddebugkey", "blockloom-debug"]
                    .iter()
                    .any(|name| alias.eq_ignore_ascii_case(name))
            {
                "Enter an upload key alias such as upload.".into()
            } else if password.chars().count() < 6
                || self.new_confirm.read(cx).text().as_deref() != Some(password.as_str())
            {
                "Enter the same password twice, with at least six characters.".into()
            } else {
                self.send(
                    Request::CreateKey,
                    json!({"path":path,"alias":alias,"storePass":password,"keyPass":password}),
                );
                // These become the signing fields. The first build clears both.
                String::new()
            };
        cx.notify();
    }

    fn delivery(&mut self, action: Delivery, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(output) = &self.output else {
            return;
        };
        let bundle = output.binary.clone();
        let play = bundle.extension().is_some_and(|e| e == "aab");
        let app = output.application_id.clone();
        self.testing = true;
        self.error.clear();
        self.device_note = match &action {
            Delivery::Find => "Looking for devices…".into(),
            Delivery::Install(name) => format!("Installing and checking game startup on {name}…"),
            Delivery::Prepare => "Preparing the listing…".into(),
            Delivery::Check => "Checking listing files…".into(),
            Delivery::Capture(name) => format!("Capturing the game on {name}…"),
            Delivery::Crash(_) => "Looking up native crash frames…".into(),
        };
        let task = cx.background_spawn(async move {
            use android::listing::Listing;
            let mut devices = None;
            let mut folder = None;
            let note = match action {
                Delivery::Install(name) => {
                    android::smoke(&bundle, &app, Some(&name))?;
                    format!("Started on {name}. Received two game frames.")
                }
                Delivery::Find => {
                    let found = android::device_status()?;
                    let ready = found.iter().any(|d| d.state == "device");
                    devices = Some(found);
                    if ready && play {
                        "Choose a device. Test splits use the local debug key.".to_string()
                    } else if ready {
                        "Choose a device with the same ABI as the APK.".to_string()
                    } else {
                        "Start an emulator or connect a device and authorize USB debugging.".into()
                    }
                }
                Delivery::Prepare => {
                    folder = Some(Listing::for_bundle(&bundle)?.prepare()?);
                    "Complete the text files and add images/featureGraphic.png (1024 by 500). Capture two to eight phone screenshots.".into()
                }
                Delivery::Check => android::listing::check(&Listing::for_bundle(&bundle)?.folder)?,
                Delivery::Crash(path) => android::crashes::symbolize(&bundle, &path)?,
                Delivery::Capture(name) => {
                    let path = Listing::for_bundle(&bundle)?.capture(&name)?;
                    format!("Saved {}. Review the image for notifications and private information.",path.display())
                }
            };
            Ok::<_, String>((devices, note, folder))
        });
        cx.spawn(async move |form, cx| {
            let result = task.await;
            let _ = form.update(cx, |this, cx| {
                this.testing = false;
                this.device_note.clear();
                match result {
                    Ok((devices, note, folder)) => {
                        if let Some(folder) = folder {
                            cx.open_with_system(&folder);
                        }
                        if let Some(devices) = devices {
                            this.devices = devices;
                        }
                        this.device_note = note;
                    }
                    Err(e) => this.error = e,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn browse(&mut self, crash_log: bool, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: crash_log,
            directories: !crash_log,
            multiple: false,
            prompt: Some(
                if crash_log {
                    "Choose Android crash log"
                } else {
                    "Choose output folder"
                }
                .into(),
            ),
        });
        cx.spawn(async move |form, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                if this.busy() {
                    return;
                }
                match result {
                    Ok(Some(mut paths)) => {
                        if let Some(path) = paths.pop() {
                            if crash_log {
                                this.delivery(Delivery::Crash(path), cx);
                                return;
                            }
                            this.folder.update(cx, |field, cx| {
                                field.set_text(&path.to_string_lossy(), cx)
                            });
                        }
                    }
                    Err(error) => this.error = error,
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for BuildForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let note = |text: String| {
            div()
                .w_full()
                .text_size(px(12.))
                .text_color(kit.c("textDim"))
                .child(text)
        };
        let title = |s: &'static str| div().font_weight(FontWeight::SEMIBOLD).child(s);
        let mut body = div().w_full().flex_none().flex().flex_col().gap_2();
        let mut footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .items_center()
            .gap_2();
        if let Some(job) = &self.job {
            body = body
                .child(title(if job.cancelling {
                    "Cancelling build…"
                } else {
                    "Building game"
                }))
                .child(job.step.clone())
                .child(note(job.detail.clone()));
            footer = footer.child(
                frame::button(kit, "Cancel build", false)
                    .when(job.cancelling, |b| b.opacity(0.5))
                    .when(!job.cancelling, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            if let Some(job) = &mut this.job {
                                job.cancelling = true;
                                this.poll = None;
                                this.poll_job(cx);
                                cx.notify();
                            }
                        }))
                    }),
            );
        } else {
            if !self.busy() {
                footer = footer.child(
                    frame::button(kit, "Close", false)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismiss))),
                );
            }
            if let Some(output) = &self.output {
                let server =
                    matches!(&self.dedicated.read(cx).control,Control::Check(c) if c.checked);
                let play = output.binary.extension().is_some_and(|ext| ext == "aab");
                let xr = output
                    .play
                    .as_ref()
                    .is_some_and(|summary| summary.android_xr);
                body = body
                    .child(title("Build complete"))
                    .child(note(if xr {
                        "Use the dedicated Android XR track in Play Console. Test with a headset and controllers.".into()
                    } else if play {
                        "Upload this signed bundle to Google Play".into()
                    } else if server {
                        "Dedicated server. Open README.txt for the launch command.".into()
                    } else {
                        "Game".into()
                    }))
                    .child(output.binary.display().to_string())
                    .child(note(if play {
                        "Release files and symbols".into()
                    } else {
                        "Shareable ZIP".into()
                    }))
                    .child(output.archive.display().to_string());
                if let Some(summary) = &output.play {
                    let download = &summary.estimated_download_bytes;
                    let smallest = format!("{:.1}", download.min as f64 / 1e6);
                    let largest = format!("{:.1}", download.max as f64 / 1e6);
                    let estimate = if smallest == largest {
                        largest
                    } else {
                        format!("{smallest} to {largest}")
                    };
                    let app = summary.application_id.clone();
                    let fingerprint = summary.upload_certificate_sha256.clone();
                    let network = if summary
                        .permissions
                        .iter()
                        .any(|p| p == "android.permission.INTERNET")
                    {
                        "Network access"
                    } else {
                        "Offline"
                    };
                    body = body
                        .child(note(format!(
                            "{}   Version {} ({})",
                            app, summary.version_name, summary.version_code
                        )))
                        .child(note(format!(
                            "API {}   {}   {} splits verified   {}",
                            summary.target_sdk,
                            summary.abis.join(", "),
                            summary.verified_splits,
                            network
                        )))
                        .child(note(format!(
                            "Estimated download {estimate} MB. Bundle {:.1} MB.",
                            output.size as f64 / 1e6
                        )))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(frame::button(kit, "Copy application ID", false).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            app.clone(),
                                        ));
                                        this.device_note = "Copied the application ID.".into();
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    frame::button(kit, "Copy upload key SHA-256", false).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                fingerprint.clone(),
                                            ));
                                            this.device_note =
                                                "Copied the upload certificate fingerprint.".into();
                                            cx.notify();
                                        }),
                                    ),
                                ),
                        );
                } else if output.size > 0 {
                    body = body.child(note(format!("{:.1} MB", output.size as f64 / 1048576.)));
                }
                for warning in &output.warnings {
                    body = body.child(note(warning.clone()));
                }
                let report = output.dir.join("play-release.json");
                let dir = output.dir.clone();
                let archive = if play {
                    output.binary.clone()
                } else {
                    output.archive.clone()
                };
                body = body.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            frame::button(kit, "Open folder", false)
                                .on_click(move |_, _, cx| cx.open_with_system(&dir)),
                        )
                        .child(
                            frame::button(
                                kit,
                                if play { "Show bundle" } else { "Show ZIP" },
                                false,
                            )
                            .on_click(move |_, _, cx| cx.reveal_path(&archive)),
                        )
                        .when(play, |row| {
                            row.child(
                                frame::button(kit, "Open report", false)
                                    .on_click(move |_, _, cx| cx.open_with_system(&report)),
                            )
                        }),
                );
                if play || output.binary.extension().is_some_and(|e| e == "apk") {
                    if !self.device_note.is_empty() {
                        body = body.child(note(self.device_note.clone()));
                    }
                    if !self.testing {
                        body = body.child(
                            div()
                                .flex()
                                .gap_2()
                                .when(play && !xr, |buttons| {
                                    buttons
                                        .child(frame::button(kit, "Open listing", false).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.delivery(Delivery::Prepare, cx)
                                            }),
                                        ))
                                        .child(frame::button(kit, "Check listing", false).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.delivery(Delivery::Check, cx)
                                            }),
                                        ))
                                })
                                .child(frame::button(kit, "Find test devices", false).on_click(
                                    cx.listener(|this, _, _, cx| this.delivery(Delivery::Find, cx)),
                                )),
                        );
                        if play {
                            body =
                                body.child(div().flex().child(
                                    frame::button(kit, "Read crash log…", false).on_click(
                                        cx.listener(|this, _, _, cx| this.browse(true, cx)),
                                    ),
                                ));
                        }
                        for device in self.devices.iter().filter(|d| d.state == "device") {
                            let serial = device.serial.clone();
                            let capture = serial.clone();
                            body = body.child(note(format!(
                                "{}   {}   API {}   {} KB pages",
                                serial,
                                device.abis.join(", "),
                                device.api_level,
                                device.page_size / 1024
                            )));
                            if let Err(reason) = device.build_target() {
                                body = body.child(note(reason.into()));
                                continue;
                            }
                            let buttons = div()
                                .flex()
                                .gap_2()
                                .child(
                                    frame::action_button(
                                        kit,
                                        format!("test-{serial}"),
                                        "Install and run",
                                        false,
                                        true,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.delivery(Delivery::Install(serial.clone()), cx)
                                        },
                                    )),
                                )
                                .when(play && !xr, |row| {
                                    row.child(
                                        frame::action_button(
                                            kit,
                                            format!("shot-{capture}"),
                                            "Screenshot",
                                            false,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.delivery(
                                                    Delivery::Capture(capture.clone()),
                                                    cx,
                                                )
                                            }),
                                        ),
                                    )
                                });
                            body = body.child(buttons);
                        }
                    }
                }
                if !self.testing {
                    footer = footer.child(frame::button(kit, "Build again", true).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.output = None;
                            this.device_note.clear();
                            this.devices.clear();
                            this.error.clear();
                            if this.signing.is_some()
                                && android::is_android(&this.targets[this.index].triple)
                            {
                                this.send(Request::Keyring, json!({}));
                            }
                            cx.notify();
                        }),
                    ));
                }
            } else {
                if !self.targets.is_empty() || self.pending.is_some() {
                    body = body.child(title("Platform")).child(self.platform.clone());
                }
                if let Some(t) = self.targets.get(self.index) {
                    body = body
                        .child(note(t.note.clone()))
                        .children(t.download_mib.filter(|_| !t.ready).map(|size| {
                            note(format!(
                                "Building downloads about {size} MB once, for every project."
                            ))
                        }))
                        .child(title("Output folder"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(self.folder.clone())
                                .child(frame::button(kit, "Browse", false).on_click(
                                    cx.listener(|this, _, _, cx| this.browse(false, cx)),
                                )),
                        );
                    if android::is_android(&t.triple) {
                        let arm = t.triple == android::ARM64_TRIPLE;
                        let play = arm
                            && matches!(&self.play.read(cx).control, Control::Check(c) if c.checked);
                        if arm {
                            body = body.child(self.play.clone());
                        }
                        if self.android.headset {
                            body = body.child(note(if play {
                                "Android XR only. Requires a headset and controllers. Turn off VR headset in Project settings for phones and tablets.".into()
                            } else {
                                "Standalone Quest APK. Choose a Play bundle for Android XR.".into()
                            }));
                        }
                        if play {
                            body = body
                                .child(self.play_x64.clone())
                                .child(self.play_asset_packs.clone());
                            if self.release.saving.is_some() {
                                body = body.child(note("Saving app details…".into()));
                            } else if self.release.editing {
                                let column = |label, field: &Input| {
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(title(label))
                                        .child(field.clone())
                                };
                                body = body
                                    .child(title("Application ID"))
                                    .child(self.release.id.clone())
                                    .child(note("Use an ID under your own domain. For updates, keep the ID and increase the version code.".into()))
                                    .child(div().flex().gap_2()
                                        .child(column("Version code", &self.release.code))
                                        .child(column("Version name", &self.release.name)))
                                    .child(frame::button(kit, "Save app details", false)
                                        .on_click(cx.listener(|this, _, _, cx| this.save_release(cx))));
                            } else {
                                body = body
                                    .child(note(format!(
                                        "{}   Version {}   Code {}",
                                        self.android.application_id.trim(),
                                        self.android.version_name_or_default(),
                                        self.android.version_code
                                    )))
                                    .child(frame::button(kit, "Edit app details", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.release.editing = true;
                                            this.error.clear();
                                            cx.notify();
                                        }),
                                    ));
                            }
                        }
                        if self.multiplayer {
                            body = body.child(note(
                                "Multiplayer is on. This build requests internet access.".into(),
                            ));
                        }
                        if play && self.release.editing {
                            body = body.child(note(
                                "Save these details in the project to continue to signing.".into(),
                            ));
                        } else if let Some(signing) = &self.signing {
                            if play
                                && let Err(error) =
                                    android::play::check_settings(&self.android, &t.triple)
                            {
                                body = body.child(note(error));
                            }
                            let status = signing.status.as_ref();
                            let saved = status.is_some_and(|s| s.store_saved || s.key_saved);
                            body = body
                                .child(title("Release signing"))
                                .child(note(signing.description.clone()))
                                .when(saved, |b| b.child(note("Leave a password blank to reuse it from the system keyring.".into())))
                                .child(title("Keystore password"))
                                .child(signing.store.clone())
                                .child(title("Key password"))
                                .child(signing.key.clone())
                                .when(status.is_some_and(|s| s.available), |b| b.child(signing.remember.clone()))
                                .when(saved && self.pending.is_none(), |b| b.child(
                                    frame::button(kit, "Forget saved passwords", false)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send(Request::Forget, json!({}));
                                            cx.notify();
                                        }))
                                ));
                        } else if play {
                            if self.pending.is_none() {
                                body = body
                                    .child(title("Create a Google Play upload key"))
                                    .child(note("To use an existing key, select it in Project settings. Keep a backup of the new key and password outside the project.".into()))
                                    .child(title("New keystore file"))
                                    .child(div().flex().gap_2()
                                        .child(self.new_key.clone())
                                        .child(frame::button(kit, "Choose file", false)
                                            .on_click(cx.listener(|this, _, _, cx| this.choose_key(cx)))))
                                    .child(title("Key alias")).child(self.new_alias.clone())
                                    .child(title("Password")).child(self.new_password.clone())
                                    .child(title("Confirm password")).child(self.new_confirm.clone())
                                    .child(frame::button(kit, "Create and use key", false)
                                        .on_click(cx.listener(|this, _, _, cx| this.create_key(cx))));
                            } else {
                                body = body.child(note("Setting up your upload key…".into()));
                            }
                        } else {
                            body =
                                body.child(note("Uses the debug signing key for this APK.".into()));
                        }
                    }
                    if self.checkpoint {
                        body = body.child(note("Builds an offline game for this computer. Player saves stay out of the build. Check archive access under Checkpoints.".into()));
                    } else {
                        body = body
                            .child(self.fast.clone())
                            .child(note(t.fast_note.clone()));
                        if t.host && self.multiplayer {
                            body = body.child(self.dedicated.clone());
                        }
                        if matches!(&self.dedicated.read(cx).control, Control::Check(c) if c.checked)
                        {
                            body=body.child(note("Export a separate server ZIP for this platform. It includes the sealed game and start instructions. Build a player separately for each device.".into()));
                        } else if !script::is_web(&t.triple) && !android::is_android(&t.triple) {
                            body = body.child(self.hdr.clone()).child(note(t.hdr_note.clone()));
                        }
                        if !t.look2d_note.is_empty() {
                            body = body.child(note(t.look2d_note.clone()));
                        }
                    }
                }
                let enabled = self.pending.is_none() && self.args(cx).is_some();
                let download = self
                    .targets
                    .get(self.index)
                    .is_some_and(|t| !t.ready && t.download_mib.is_some());
                let action = if download {
                    "Download and build"
                } else {
                    "Build"
                };
                footer = footer.child(
                    frame::button(kit, action, true)
                        .when(!enabled, |b| b.opacity(0.45).cursor_default())
                        .when(enabled, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                        }),
                );
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .child(
                div()
                    .id("build-fields")
                    .flex_1()
                    .min_h_0()
                    .list_scroll_y(window, cx)
                    .child(body),
            )
            .when(!self.error.is_empty(), |form| {
                let color = if self.error == "Build cancelled." {
                    "textDim"
                } else {
                    "danger"
                };
                form.child(
                    div()
                        .id("build-error")
                        .flex_none()
                        .max_h(px(96.))
                        .list_scroll_y(window, cx)
                        .child(div().text_color(kit.c(color)).child(self.error.clone())),
                )
            })
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{Job, Request, options, release_settings};
    use blockloom_core::{android, build::TargetStatus, script};
    use serde_json::json;

    #[test]
    fn play_app_details_retain_signing_and_reject_a_bad_version() {
        let android = android::AndroidSettings {
            keystore: "private.jks".into(),
            key_alias: "upload".into(),
            keep_screen_on: true,
            ..Default::default()
        };
        let edit = |id, code, name| release_settings(&android, id, code, name);
        let result = edit(" org.studio.pond ", " 8 ", " 2.0 ").unwrap();
        assert_eq!(result.application_id, "org.studio.pond");
        assert_eq!(result.version_code, 8);
        assert_eq!(result.version_name, "2.0");
        assert_eq!(result.keystore, android.keystore);
        assert!(result.keep_screen_on);
        android::play::check_settings(&result, android::ARM64_TRIPLE).unwrap();
        for invalid in ["", "4294967296", "-5", "0", "2100000001", "2.0"] {
            assert!(edit("org.studio.pond", invalid, "1").is_err());
        }
        assert!(edit("com.example.pond", "8", "2").is_err());
        assert!(edit("org.studio.pond", "8", "").is_err());
    }

    #[test]
    fn build_options_respect_platform_and_compiler_availability() {
        let mut target = TargetStatus {
            triple: "x86_64-unknown-linux-gnu".into(),
            label: "Linux".into(),
            host: true,
            ready: true,
            note: String::new(),
            fast_ready: true,
            fast_note: String::new(),
            hdr: true,
            hdr_note: String::new(),
            look2d_note: String::new(),
            download_mib: None,
        };
        let mut foreign = target.clone();
        foreign.host = false;
        let mut unavailable = target.clone();
        unavailable.ready = false;
        unavailable.download_mib = Some(7);
        assert!(super::room_options(&foreign, "out").is_none());
        assert!(super::room_options(&unavailable, "out").is_none());
        assert_eq!(
            super::room_options(&target, "out").unwrap(),
            json!({"target":target.triple, "path":"out", "fast":false, "hdr":false})
        );
        let targets = vec![foreign, unavailable, target.clone()];
        assert_eq!(
            super::visible_targets(targets.clone(), true),
            [target.clone()]
        );
        assert_eq!(super::visible_targets(targets.clone(), false), targets);
        assert!(options(&target, "  ", true, true).is_none());
        assert_eq!(
            options(&target, " out ", true, true).unwrap(),
            json!({"target":target.triple, "path":"out", "fast":true, "hdr":true})
        );
        target.ready = false;
        assert!(options(&target, "out", false, false).is_none());
        // One that only needs its files builds too, and gets them first.
        target.download_mib = Some(110);
        let args = options(&target, "out", false, false).unwrap();
        assert_eq!(args["addPlatform"], true);
        assert!(args["fast"].is_null());
        target.ready = true;
        target.fast_ready = false;
        for triple in [android::ARM64_TRIPLE, script::WEB_TARGET] {
            target.triple = triple.into();
            let args = options(&target, "out", true, true).unwrap();
            assert_eq!(args["fast"], false);
            assert_eq!(args["hdr"], false);
        }
    }

    #[test]
    fn cancellation_before_start_waits_for_an_id_and_is_sent_once() {
        let mut job = Job {
            cancelling: true,
            ..Default::default()
        };
        assert!(job.next().is_none());
        let running = json!({"id":42, "state":"running", "step":"Preparing", "detail":"Ball"});
        assert!(job.accept(running.clone()).unwrap().is_none());
        assert_eq!(job.step, "Preparing");
        assert_eq!(job.detail, "Ball");
        assert!(matches!(job.next(), Some(Request::Cancel)));
        job.accept(running).unwrap();
        assert!(matches!(job.next(), Some(Request::Poll)));
        assert_eq!(
            job.accept(json!({"id":42, "state":"cancelled"}))
                .err()
                .unwrap(),
            "Build cancelled."
        );
    }

    #[test]
    fn output_is_only_accepted_for_the_current_job() {
        let mut job = Job {
            id: Some(7),
            ..Default::default()
        };
        let mut result = json!({"id":8,"state":"complete","built":{
            "dir":"out","binary":"out/Game","archive":"Game.zip","size":1234}});
        assert!(job.accept(result.clone()).is_err());
        result["id"] = json!(7);
        let output = job.accept(result).unwrap().unwrap();
        assert_eq!(output.archive.to_str(), Some("Game.zip"));
        assert_eq!(output.size, 1234);
        assert!(job.accept(json!({"id":7,"state":"complete"})).is_err());
        assert_eq!(
            job.accept(json!({"id":7,"state":"failed","error":"No space"}))
                .err()
                .unwrap(),
            "No space"
        );
    }
}

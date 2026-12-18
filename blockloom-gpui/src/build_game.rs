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
    Start,
    Poll,
    Cancel,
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
    size: u64,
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
    if !target.ready || path.is_empty() {
        return None;
    }
    Some(json!({
        "target": target.triple, "path": path, "fast": fast && target.fast_ready,
        "hdr": hdr && !android::is_android(&target.triple) && !script::is_web(&target.triple)
    }))
}

struct Signing {
    description: String,
    store: Input,
    key: Input,
    remember: Input,
    status: Option<android::KeyringStatus>,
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
    signing: Option<Signing>,
    job: Option<Job>,
    poll: Option<Task<()>>,
    output: Option<Output>,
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
            signing,
            job: None,
            poll: None,
            output: None,
            error: String::new(),
        };
        form.send(Request::Targets, json!({}));
        form
    }

    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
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
                            if !t.ready {
                                " (unavailable)"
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
        let checked =
            |field: &Input| matches!(&field.read(cx).control, Control::Check(c) if c.checked);
        options(
            target,
            &self.folder.read(cx).text()?,
            checked(&self.fast),
            checked(&self.hdr),
        )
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
                    serde_json::from_value::<Vec<TargetStatus>>(v).map_err(|e| e.to_string())
                }) {
                    Ok(list) if !list.is_empty() => {
                        self.targets = list;
                        self.select(self.targets.iter().position(|t| t.ready).unwrap_or(0), cx);
                    }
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

    fn browse(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose output folder".into()),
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
        let mut body = div()
            .id("build-fields")
            .flex_1()
            .min_h_0()
            .list_scroll_y(window, cx)
            .flex()
            .flex_col()
            .gap_2();
        let mut footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .items_center()
            .gap_2();
        if !self.error.is_empty() {
            let color = if self.error == "Build cancelled." {
                "textDim"
            } else {
                "danger"
            };
            body = body.child(div().text_color(kit.c(color)).child(self.error.clone()));
        }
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
            footer = footer.child(
                frame::button(kit, "Close", false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismiss))),
            );
            if let Some(output) = &self.output {
                body = body
                    .child(title("Build complete"))
                    .child(note("Game".into()))
                    .child(output.binary.display().to_string())
                    .child(note("Shareable ZIP".into()))
                    .child(output.archive.display().to_string());
                if output.size > 0 {
                    body = body.child(note(format!("{:.1} MB", output.size as f64 / 1048576.)));
                }
                let dir = output.dir.clone();
                let archive = output.archive.clone();
                body = body.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            frame::button(kit, "Open folder", false)
                                .on_click(move |_, _, cx| cx.open_with_system(&dir)),
                        )
                        .child(
                            frame::button(kit, "Show ZIP", false)
                                .on_click(move |_, _, cx| cx.reveal_path(&archive)),
                        ),
                );
                footer = footer.child(frame::button(kit, "Build again", true).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.output = None;
                        if this.signing.is_some()
                            && android::is_android(&this.targets[this.index].triple)
                        {
                            this.send(Request::Keyring, json!({}));
                        }
                        cx.notify();
                    }),
                ));
            } else {
                if !self.targets.is_empty() || self.pending.is_some() {
                    body = body.child(title("Platform")).child(self.platform.clone());
                }
                if let Some(t) = self.targets.get(self.index) {
                    body = body
                        .child(note(t.note.clone()))
                        .child(title("Output folder"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(self.folder.clone())
                                .child(
                                    frame::button(kit, "Browse…", false)
                                        .on_click(cx.listener(|this, _, _, cx| this.browse(cx))),
                                ),
                        );
                    if android::is_android(&t.triple) {
                        if let Some(signing) = &self.signing {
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
                        } else {
                            body =
                                body.child(note("Uses the debug signing key for this APK.".into()));
                        }
                    }
                    body = body
                        .child(self.fast.clone())
                        .child(note(t.fast_note.clone()));
                    if !script::is_web(&t.triple) && !android::is_android(&t.triple) {
                        body = body.child(self.hdr.clone()).child(note(t.hdr_note.clone()));
                    }
                    if !t.look2d_note.is_empty() {
                        body = body.child(note(t.look2d_note.clone()));
                    }
                }
                let enabled = self.pending.is_none() && self.args(cx).is_some();
                footer = footer.child(
                    frame::button(kit, "Build", true)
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
            .child(body)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{Job, Request, options};
    use blockloom_core::{android, build::TargetStatus, script};
    use serde_json::json;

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
        };
        assert!(options(&target, "  ", true, true).is_none());
        assert_eq!(
            options(&target, " out ", true, true).unwrap(),
            json!({"target":target.triple, "path":"out", "fast":true, "hdr":true})
        );
        target.ready = false;
        assert!(options(&target, "out", false, false).is_none());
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

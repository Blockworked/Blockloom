//! Only an explicit release request can cross the private draft boundary.
use crate::{
    Editor,
    backend::Command,
    frame,
    loom_auth::{self, Server, Session},
    loom_publish::{self, Released, Status},
};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    list_scroll::ListScroll,
};
use blockstitch_view::controls::{Check, Control, Field};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
};

pub(super) type Account = Rc<RefCell<Option<Session>>>;
pub(super) struct Dismiss;
type Input = Entity<StitchControl>;

pub(super) fn enabled() -> bool {
    std::env::var("BLOCKLOOM_PUBLISH").as_deref() != Ok("0")
}

fn verify(state: &Value, args: &Value) -> Result<(), String> {
    let sync = &state["sync"];
    if !args["path"].is_string()
        || args["path"] != state["project_path"]
        || !args["id"].is_string()
        || args["id"] != state["project"]["id"]
        || state["running"] != false
    {
        return Err("The project changed: stop playback and reopen Publish to Loom.".into());
    }
    if sync["owns_lock"] != true
        || sync["attached"] != false
        || !sync["session"].is_string()
        || sync["owner"]["session"] != sync["session"]
        || sync["revision"] != sync["disk_revision"]
    {
        return Err("The folder changed or another editor owns it: reopen the project in its owning editor.".into());
    }
    Ok(())
}

// Ordered after pending edits. Refuse a stale folder before dispatch can reload it.
pub(super) fn snapshot(backend: &blockloom_app::Backend, args: &Value) -> Result<Value, String> {
    let read = || -> Result<Value, String> {
        let state = serde_json::from_str(&backend.state_json()?).map_err(|e| e.to_string())?;
        verify(&state, args)?;
        Ok(state)
    };
    let mut state = read()?;
    if args["save"] == true {
        drop(state);
        let revision = backend.dispatch("save_project", json!({}))?;
        state = read()?;
        if state["sync"]["dirty"] != false || state["sync"]["revision"] != revision {
            return Err("Local save changed: check the project again.".into());
        }
    }
    let mut snapshot =
        json!({"revision": state["sync"]["revision"], "owner":state["sync"]["session"]});
    snapshot["project"] = state["project"].take();
    Ok(snapshot)
}

pub(super) fn build_snapshot(
    backend: &blockloom_app::Backend,
    args: &Value,
    mut initial: Value,
) -> Result<Value, String> {
    let mut check = args.clone();
    check["save"] = json!(false);
    let verify_current = || -> Result<(), String> {
        if snapshot(backend, &check)? != initial {
            return Err("Project changed during export: check it again before sharing.".into());
        }
        Ok(())
    };
    verify_current()?;
    let result = backend.dispatch(
        "build_game",
        json!({"path":args["output"],"target":"wasm32-unknown-unknown","streamScenes":true}),
    )?;
    verify_current()?;
    initial["dir"] = result["dir"].clone();
    Ok(initial)
}

#[derive(Clone, Copy, PartialEq)]
enum Intent {
    Check,
    Private,
    Public,
}

fn valid(title: &str, description: &str) -> bool {
    (1..=100).contains(&title.trim().encode_utf16().count())
        && !title.trim().chars().any(|c| c < ' ')
        && description.trim().encode_utf16().count() <= 800
}

fn allowed(intent: Intent, valid: bool, checked: bool, consent: bool) -> bool {
    intent == Intent::Check || (valid && checked && (intent == Intent::Private || consent))
}

fn still_current(path: &std::path::Path, revision: u64, owner: &str) -> Result<(), String> {
    use blockloom_core::sync::{read_lock, read_revision};
    if read_revision(path) != revision || read_lock(path).is_none_or(|lock| lock.session != owner) {
        return Err("The local project changed: reopen it and check again.".into());
    }
    Ok(())
}

fn fingerprint(copy: &Value) -> Result<[u8; 32], String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, copy).map_err(|e| e.to_string())?;
    Ok(hash.finalize().into())
}

enum Outcome {
    SignedIn(Session),
    SignedOut(Option<String>),
    Checked([u8; 32], Option<Status>),
    Preview(String),
    Release(loom_publish::Draft, u64, String),
    Published(Released),
    Withdrawn(Status),
    CopySaved(PathBuf),
}

// What a withdrawal leaves public, said before the user confirms it.
fn withdraw_prompt(loom: &Status, release: &loom_publish::Release) -> String {
    if release.state == "pending" {
        return format!(
            "Withdraw the review of v{}? It won't become public. Public versions stay as they are.",
            release.revision
        );
    }
    match loom.fallback() {
        Some(older) => format!(
            "Withdraw v{}? The game link will open v{} instead.",
            release.revision, older.revision
        ),
        None => format!(
            "Withdraw v{}? The game link will stop working. Your project and Loom draft stay.",
            release.revision
        ),
    }
}

fn publish_label(loom: Option<&Status>, as_new: bool) -> &'static str {
    match loom.filter(|_| !as_new) {
        Some(s) if s.app() => "Submit for review",
        Some(s) if s.live().is_some() => "Publish update",
        _ => "Publish now",
    }
}

pub(super) struct Form {
    kit: Rc<Kit>,
    account: Account,
    server: Server,
    commands: Sender<Command>,
    path: PathBuf,
    id: Value,
    title: Input,
    description: Input,
    consent: Input,
    pending: Option<(u64, Intent)>,
    busy: Option<String>,
    committing: bool,
    checked: Option<[u8; 32]>,
    hosted: bool,
    output: Option<tempfile::TempDir>,
    loom: Option<Status>,
    confirm: Option<(String, String)>,
    as_new: bool,
    preview: Option<String>,
    published: Option<String>,
    in_review: Option<u64>,
    copied: bool,
    // The sign-in link, shown only when the browser didn't open.
    link: Option<String>,
    link_copied: bool,
    error: Option<String>,
    offer_new: bool,
    offer_copy: bool,
    copy_saved: Option<PathBuf>,
    location: PathBuf,
}

impl EventEmitter<Dismiss> for Form {}

impl Form {
    pub(super) fn new(
        editor: &Editor,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kit = editor.kit.clone();
        let mut input = |spec, label: &str| {
            cx.new(|cx| {
                let mut c = StitchControl::new(spec, kit.clone(), window, cx);
                c.size = Some((width, 32.));
                c.set_accessible_name(Some(label.into()), cx);
                c
            })
        };
        let field = |text: &str| {
            Control::Field(Field {
                enabled: true,
                text: text.into(),
                ..Default::default()
            })
        };
        let state = &editor.state;
        let title = input(
            field(state["project"]["name"].as_str().unwrap_or_default()),
            "Game title",
        );
        let description = input(field(""), "Description");
        let consent = input(
            Control::Check(Check {
                enabled: true,
                text: "I agree to share the complete project.".into(),
                ..Default::default()
            }),
            "Share the complete project",
        );
        for control in [&title, &description, &consent] {
            cx.subscribe(control, |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Edited(_)) {
                    this.reset_consent(cx);
                    this.preview = None;
                }
                cx.notify();
            })
            .detach();
        }
        let mut form = Self {
            kit,
            account: editor.loom_account.clone(),
            server: Server::current(),
            commands: editor.commands.clone(),
            path: PathBuf::from(state["project_path"].as_str().unwrap_or_default()),
            id: state["project"]["id"].clone(),
            title,
            description,
            consent,
            pending: None,
            busy: None,
            committing: false,
            checked: None,
            hosted: false,
            output: None,
            loom: None,
            confirm: None,
            as_new: false,
            preview: None,
            published: None,
            in_review: None,
            copied: false,
            link: None,
            link_copied: false,
            error: None,
            offer_new: false,
            offer_copy: false,
            copy_saved: None,
            location: PathBuf::from(state["default_project_location"].as_str().unwrap_or(".")),
        };
        let current = form.account.borrow().as_ref().map(Session::server);
        match current {
            Some(server) if server == form.server => form.request(Intent::Check, cx),
            Some(_) => form.switch(form.server, cx),
            None => form.restore(cx),
        }
        form
    }

    /// Signs back in from the credential store without opening a browser.
    fn restore(&mut self, cx: &mut Context<Self>) {
        let server = self.server;
        self.run(
            format!("Checking {} sign-in…", server.label()),
            move || {
                Ok(match loom_auth::restore(server)? {
                    Some(session) => Outcome::SignedIn(session),
                    None => Outcome::SignedOut(None),
                })
            },
            cx,
        );
    }

    /// Sets the current sign-in aside, still stored, and restores the other server's.
    fn switch(&mut self, server: Server, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Err(e) = server.choose() {
            self.error = Some(e);
            cx.notify();
            return;
        }
        if let Some(session) = self.account.replace(None) {
            session.set_aside();
        }
        self.server = server;
        self.finish(Ok(Outcome::SignedOut(None)), cx);
        self.restore(cx);
    }

    pub(super) fn committing(&self) -> bool {
        self.committing
    }

    fn reset_consent(&self, cx: &mut App) {
        self.consent.update(cx, |c, cx| {
            if let Control::Check(check) = &mut c.control {
                check.checked = false;
            }
            cx.notify();
        });
    }

    fn metadata(&self, cx: &App) -> (String, String) {
        (
            self.title.read(cx).text().unwrap_or_default().trim().into(),
            self.description.read(cx).text().unwrap_or_default(),
        )
    }

    fn can(&self, intent: Intent, cx: &App) -> bool {
        let (title, description) = self.metadata(cx);
        let consent =
            matches!(&self.consent.read(cx).control, Control::Check(check) if check.checked);
        // A pending review blocks sharing another revision until it is withdrawn.
        let waiting = intent == Intent::Public
            && !self.as_new
            && self.loom.as_ref().is_some_and(|s| s.pending().is_some());
        self.busy.is_none()
            && self.published.is_none()
            && self.in_review.is_none()
            && self.confirm.is_none()
            && !waiting
            && self.account.borrow().is_some()
            && allowed(
                intent,
                valid(&title, &description),
                self.checked.is_some(),
                consent,
            )
    }

    fn request(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if !self.can(intent, cx) {
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        self.reset_consent(cx);
        self.error = None;
        self.preview = None;
        self.committing = intent != Intent::Check;
        self.busy = Some(
            if self.committing {
                "Saving locally…"
            } else {
                "Checking the game…"
            }
            .into(),
        );
        self.pending = Some((token, intent));
        let mut args =
            json!({"id": self.id, "path": self.path, "token":token, "save":self.committing});
        if self.hosted {
            let Ok(output) = tempfile::tempdir() else {
                self.receive(
                    token,
                    Err("Cannot create a temporary Web build: check free space.".into()),
                    cx,
                );
                return;
            };
            self.busy = Some("Building and checking the Web game…".into());
            args["output"] = json!(output.path());
            self.output = Some(output);
        }
        if self.commands.send(("_loom_snapshot", args)).is_err() {
            self.receive(
                token,
                Err("Editor unavailable: reopen Blockloom.".into()),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn receive(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some((expected, intent)) = self.pending else {
            return;
        };
        if expected != token {
            return;
        }
        self.pending = None;
        let output = self.output.take();
        let mut state = match result {
            Ok(state) => state,
            Err(e) => {
                self.finish(Err(e), cx);
                return;
            }
        };
        let Some(session) = self.account.borrow().clone() else {
            return;
        };
        let path = self.path.clone();
        let (title, description) = self.metadata(cx);
        let checked = self.checked.take();
        let as_new = self.as_new;
        let revision = state["revision"].as_u64().unwrap_or_default();
        let owner = state["owner"].as_str().unwrap_or_default().to_owned();
        let message = match intent {
            Intent::Check => "Checking",
            Intent::Private => "Saving a private draft of",
            Intent::Public => "Publishing",
        };
        self.run(
            format!("{message} {title} - local revision {revision}…"),
            move || {
                let project = blockloom_core::wire::from_wire(state["project"].take())?;
                let build = if let Some(output) = output.as_ref() {
                    let dir = PathBuf::from(
                        state["dir"]
                            .as_str()
                            .ok_or("Missing Web build: check the player installation.")?,
                    );
                    if dir.parent() != Some(output.path()) {
                        return Err("Unexpected Web build folder: check the export.".into());
                    }
                    let build = loom_publish::Hosted::open(&dir)?;
                    build.check(&session)?;
                    Some(build)
                } else {
                    None
                };
                let mut copy = if let Some(build) = &build {
                    build.manifest.clone()
                } else {
                    blockloom_app::loom_export::web_copy(&project, Some(&path))?
                };
                copy.sort_all_objects();
                let digest = fingerprint(&copy)?;
                if intent == Intent::Check {
                    let loom = if as_new {
                        None
                    } else {
                        loom_publish::status(&session, &path)?
                    };
                    return Ok(Outcome::Checked(digest, loom));
                }
                if checked != Some(digest) {
                    return Err("The game changed: check it again before sharing.".into());
                }
                still_current(&path, revision, &owner)?;
                let draft = if let Some(build) = build {
                    build.upload(&session, &path, &project.id, &title, &description, as_new)?
                } else {
                    loom_publish::upload(&session, &path, copy, &title, &description, as_new)?
                };
                if intent == Intent::Private {
                    return Ok(Outcome::Preview(draft.preview_url));
                }
                Ok(Outcome::Release(draft, revision, owner))
            },
            cx,
        );
    }

    fn withdraw(&mut self, cx: &mut Context<Self>) {
        let Some((release, _)) = self.confirm.clone() else {
            return;
        };
        let Some(session) = self.account.borrow().clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let path = self.path.clone();
        self.committing = true;
        self.run(
            "Withdrawing on Loom…".into(),
            move || loom_publish::withdraw(&session, &path, &release).map(Outcome::Withdrawn),
            cx,
        );
    }

    // Downloads the linked draft beside the project, never into it.
    fn save_copy(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let name = blockloom_core::project::folder_name(&self.metadata(cx).0);
        let picker =
            cx.prompt_for_new_path(&self.location, Some(&format!("{name} (Loom).blockloom")));
        cx.spawn(async move |form, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                match result {
                    Ok(Some(dest))
                        if dest
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("blockloom")) =>
                    {
                        let Some(session) = this.account.borrow().clone() else {
                            return;
                        };
                        let root = this.path.clone();
                        this.copy_saved = None;
                        this.run(
                            "Downloading the Loom copy…".into(),
                            move || {
                                loom_publish::save_copy(&session, &root, &dest)
                                    .map(|()| Outcome::CopySaved(dest))
                            },
                            cx,
                        );
                    }
                    Ok(Some(_)) => {
                        this.error = Some("Choose a file name ending in .blockloom.".into())
                    }
                    Ok(None) => return,
                    Err(e) => this.error = Some(format!("Couldn't choose where to save: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run(
        &mut self,
        message: String,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(message);
        self.error = None;
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |form, cx| {
            let result = task.await;
            let _ = form.update(cx, |this, cx| this.finish(result, cx));
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, result: Result<Outcome, String>, cx: &mut Context<Self>) {
        self.committing = false;
        self.busy = None;
        self.link = None;
        self.link_copied = false;
        match result {
            Err(e) => {
                self.checked = None;
                self.confirm = None;
                self.offer_new |= e.contains("new game") || e.contains("different revision");
                self.offer_copy |= !self.hosted && e.contains("different revision");
                self.error = Some(e);
                let ended = self
                    .account
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| !s.signed_in());
                if ended {
                    let warning = self.error.take();
                    self.finish(Ok(Outcome::SignedOut(warning)), cx);
                }
            }
            Ok(Outcome::SignedIn(session)) => {
                self.account.replace(Some(session));
                self.request(Intent::Check, cx);
            }
            Ok(Outcome::SignedOut(warning)) => {
                self.loom = None;
                self.confirm = None;
                self.error = warning;
                self.account.replace(None);
                self.preview = None;
                self.checked = None;
                self.offer_new = false;
                self.offer_copy = false;
                self.as_new = false;
                self.reset_consent(cx);
            }
            Ok(Outcome::Checked(copy, loom)) => {
                self.checked = Some(copy);
                self.loom = loom;
            }
            Ok(Outcome::CopySaved(path)) => self.copy_saved = Some(path),
            Ok(Outcome::Withdrawn(loom)) => {
                self.confirm = None;
                self.loom = Some(loom);
            }
            Ok(Outcome::Preview(url)) => {
                self.as_new = false;
                self.offer_new = false;
                self.offer_copy = false;
                cx.open_url(&url);
                self.preview = Some(url);
            }
            // A closed or superseded sheet cannot advance a completed upload to public.
            Ok(Outcome::Release(draft, revision, owner)) => {
                self.as_new = false;
                self.offer_new = false;
                self.offer_copy = false;
                let Some(session) = self.account.borrow().clone() else {
                    return;
                };
                let path = self.path.clone();
                self.committing = true;
                let hosted = self.hosted;
                self.run(
                    format!(
                        "Publishing {} - Loom revision {}…",
                        self.metadata(cx).0,
                        draft.revision
                    ),
                    move || {
                        still_current(&path, revision, &owner)?;
                        if hosted {
                            loom_publish::publish_build(&session, &draft)
                        } else {
                            loom_publish::publish(&session, &draft, true)
                        }
                        .map(Outcome::Published)
                    },
                    cx,
                );
            }
            Ok(Outcome::Published(Released::Public(url))) => self.published = Some(url),
            Ok(Outcome::Published(Released::InReview(revision))) => self.in_review = Some(revision),
        }
        cx.notify();
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let heading = |label: &'static str| div().font_weight(FontWeight::SEMIBOLD).child(label);
        let note = |text: &str| {
            div()
                .text_size(px(12.))
                .text_color(kit.c("textDim"))
                .child(text.to_owned())
        };
        let label = self.server.label();
        let other = self.server.other();
        let switch = |kit: &Kit, cx: &mut Context<Self>| {
            let text = match other {
                Server::Production => "Use Loom",
                Server::Canary => "Use Loom canary",
                #[cfg(debug_assertions)]
                Server::Local => "Use local Loom",
            };
            frame::button(kit, text, false)
                .on_click(cx.listener(move |this, _, _, cx| this.switch(other, cx)))
        };
        // Scroll the whole form so controls keep their hit targets when diagnostics are long.
        let mut body = div().flex_none().flex().flex_col().gap_2();
        let mut footer = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_2();
        if !self.committing {
            footer = footer.child(
                frame::button(
                    kit,
                    if self.published.is_some()
                        || self.preview.is_some()
                        || self.in_review.is_some()
                    {
                        "Done"
                    } else {
                        "Cancel"
                    },
                    false,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismiss))),
            );
        }
        let error = self
            .error
            .as_ref()
            .filter(|e| !(self.offer_copy && e.contains("different revision")))
            .map(|e| div().text_color(kit.c("danger")).child(e.clone()));
        if let Some(busy) = &self.busy {
            body = body.child(heading(label)).child(busy.clone());
            if let Some(link) = self.link.clone() {
                body = body
                    .child(
                        "Your browser didn't open. Open this link in a browser on this computer:",
                    )
                    .child(note(&link));
                footer = footer.child(
                    frame::button(
                        kit,
                        if self.link_copied {
                            "Copied"
                        } else {
                            "Copy sign-in link"
                        },
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                        this.link_copied = true;
                        cx.notify();
                    })),
                );
            }
        } else if let Some(url) = &self.published {
            let open = url.clone();
            body = body
                .child(heading("Published to Loom"))
                .child(if self.hosted {
                    format!(
                        "{} is public. Anyone with the link can play and download the game files.",
                        self.metadata(cx).0
                    )
                } else {
                    format!(
                        "{} is public. Anyone with the link can play and download the source.",
                        self.metadata(cx).0
                    )
                })
                .child(note(
                    "This game can appear in Discover. Its link opens the latest public version.",
                ))
                .child(url.clone());
            footer = footer
                .child(
                    frame::button(kit, "Open on Loom", false)
                        .on_click(move |_, _, cx| cx.open_url(&open)),
                )
                .child(
                    frame::button(kit, if self.copied { "Copied" } else { "Copy link" }, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(url) = &this.published {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                this.copied = true;
                                cx.notify();
                            }
                        })),
                );
        } else if let Some(revision) = self.in_review {
            let public = self.loom.as_ref().and_then(Status::live).map_or(
                String::from("Nothing is public until a reviewer approves it."),
                |r| format!("v{} stays public while it waits.", r.revision),
            );
            body = body
                .child(heading("Waiting for review"))
                .child(format!("v{revision} is with Loom for review. {public}"))
                .child(note(
                    "Reopen Publish to Loom to see whether it was approved.",
                ));
        } else if let Some(account) = self.account.borrow().as_ref() {
            body = body.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(format!("{label} ({})", account.name))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .when(Server::fixed().is_none(), |row| row.child(switch(kit, cx)))
                            .child(frame::button(kit, "Sign out", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if this.busy.is_some() {
                                        return;
                                    }
                                    let Some(account) = this.account.borrow().clone() else {
                                        return;
                                    };
                                    this.committing = true;
                                    this.run(
                                        "Signing out…".into(),
                                        move || Ok(Outcome::SignedOut(account.sign_out().err())),
                                        cx,
                                    );
                                },
                            ))),
                    ),
            );
            if let Some(text) = account.note() {
                body = body.child(note(&text));
            }
            if let Some(url) = self.preview.clone() {
                body = body
                    .child(heading("Private preview ready"))
                    .child("Only you can open this draft. Public versions are unchanged.")
                    .child(
                        div().flex().child(
                            frame::button(kit, "Open preview", false)
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        ),
                    );
                footer = footer.child(
                    frame::button(kit, "Review for publishing", true)
                        .on_click(cx.listener(|this, _, _, cx| this.request(Intent::Check, cx))),
                );
            } else {
                let (title, description) = self.metadata(cx);
                body = body
                    .child(heading(if self.as_new {
                        "New game on Loom"
                    } else {
                        "Game details"
                    }))
                    .child(format!("Title ({}/100)", title.encode_utf16().count()))
                    .child(self.title.clone())
                    .child(format!(
                        "Description ({}/800)",
                        description.encode_utf16().count()
                    ))
                    .child(self.description.clone())
                    .child(heading(if self.hosted {
                        "Playable Web build"
                    } else {
                        "Editable Loom project"
                    }))
                    .child(note(if self.hosted {
                        "Checking runs the project’s build tools locally and verifies the player version on Loom. Playing requires WebGPU."
                    } else {
                        "Choose a Web build for desktop scripts, plugins and streamed scenes."
                    }));
                let switch_format = if self.hosted {
                    "Use editable project"
                } else {
                    "Use playable Web build"
                };
                body = body.child(
                    frame::button(kit, switch_format, false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.hosted = !this.hosted;
                            this.checked = None;
                            this.error = None;
                            this.reset_consent(cx);
                            this.consent.update(cx, |c, cx| {
                                let name = if this.hosted {
                                    "Share this playable build"
                                } else {
                                    "Share the complete project"
                                };
                                c.set_accessible_name(Some(name.into()), cx);
                                if let Control::Check(check) = &mut c.control {
                                    check.text = if this.hosted {
                                        "I agree to share this playable build."
                                    } else {
                                        "I agree to share the complete project."
                                    }
                                    .into();
                                }
                                cx.notify();
                            });
                            cx.notify();
                        },
                    )),
                );
                body = body.children(error);
                if !valid(&title, &description) {
                    body =
                        body.child(div().text_color(kit.c("danger")).child(
                            "Enter a one-line title and keep both fields within their limits.",
                        ));
                }
                if let Some(loom) = self.loom.clone().filter(|_| !self.as_new) {
                    body = body.child(heading("On Loom")).child(loom.summary());
                    if let Some(reason) = loom.reason() {
                        body = body.child(format!("Reviewer's note: {reason}"));
                    }
                    if let Some((_, prompt)) = &self.confirm {
                        body = body.child(prompt.clone()).child(
                            div()
                                .flex()
                                .gap_2()
                                .child(frame::button(kit, "Keep it", false).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.confirm = None;
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    frame::button(kit, "Withdraw", true)
                                        .on_click(cx.listener(|this, _, _, cx| this.withdraw(cx))),
                                ),
                        );
                    } else {
                        let mut row = div().flex().flex_wrap().gap_2();
                        if loom.live().is_some() {
                            let url = loom.url();
                            row = row.child(
                                frame::button(kit, "Open on Loom", false)
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            );
                        }
                        for (release, label) in [
                            (loom.live(), "Withdraw public version"),
                            (loom.pending(), "Withdraw review"),
                        ] {
                            let Some(release) = release else { continue };
                            if self.hosted {
                                let url = format!("{}/?tab=mine", account.origin());
                                row = row.child(
                                    frame::button(kit, "Manage releases on Loom", false)
                                        .on_click(move |_, _, cx| cx.open_url(&url)),
                                );
                                break;
                            }
                            let pick = (release.id.clone(), withdraw_prompt(&loom, release));
                            row = row.child(frame::button(kit, label, false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if this.busy.is_none() {
                                        this.confirm = Some(pick.clone());
                                        cx.notify();
                                    }
                                }),
                            ));
                        }
                        body = body.child(row);
                    }
                    if let Some(pending) = loom.pending() {
                        body = body.child(
                            div()
                                .text_size(px(12.))
                                .text_color(kit.c("textDim"))
                                .child(format!(
                                    "Withdraw the review of v{} to share a newer version.",
                                    pending.revision
                                )),
                        );
                    }
                }
                if self.offer_copy && !self.as_new {
                    body = body
                        .child(heading("Loom has a newer version"))
                        .child("This game changed on Loom after this project last matched it. Your project wasn't uploaded and nothing was overwritten.");
                    if let Some(dest) = &self.copy_saved {
                        let file = dest.file_name().unwrap_or_default().to_string_lossy();
                        body = body.child(format!(
                            "Saved the Loom copy as {file}. Your project wasn't changed. To open it, choose File, then Import a game."
                        ));
                    }
                }
                if self.offer_new && !self.as_new {
                    let mut row = div().flex().flex_wrap().gap_2();
                    if self.offer_copy {
                        row = row.child(
                            frame::button(kit, "Save Loom copy", false)
                                .on_click(cx.listener(|this, _, _, cx| this.save_copy(cx))),
                        );
                    }
                    body = body.child(row.child(
                        frame::button(kit, "Publish as new game", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                if this.busy.is_some() {
                                    return;
                                }
                                this.as_new = true;
                                this.title.update(cx, |field, cx| field.set_text("", cx));
                                this.request(Intent::Check, cx);
                            },
                        )),
                    ));
                }
                if self.as_new {
                    body = body.child(note("Choose a title for a separate game. Your next upload will link this folder to the new game."));
                }
                if self.checked.is_none() {
                    footer =
                        footer.child(frame::button(kit, "Check again", true).on_click(
                            cx.listener(|this, _, _, cx| this.request(Intent::Check, cx)),
                        ));
                } else {
                    let review = !self.as_new && self.loom.as_ref().is_some_and(Status::app);
                    body = body.child(heading("Local project check passed"))
                        .child(note("Save stays local. Test privately saves a draft only you can open and launches it in your browser."))
                        .child(self.consent.clone())
                        .child(if self.hosted {
                            "Anyone can play and extract the game data, compiled scripts and assets, including unused files. Remove private files before publishing."
                        } else if review {
                            "This includes scripts, comments, data and unused assets in the Loom copy. Once a reviewer approves it, anyone can play and download its source."
                        } else {
                            "This includes scripts, comments, data and unused assets in the Loom copy. Anyone can play and download its source."
                        })
                        .child(format!("Your name, {}, will be public. The game can appear in Discover.",account.name))
                        .child(note(if review {
                            "This project is an app on Loom, so a reviewer checks each version. Public versions stay until a new one is approved."
                        } else {
                            "Publishing an update changes what players see at the same game link."
                        }));
                    for (intent, label) in [
                        (Intent::Private, "Test privately"),
                        (
                            Intent::Public,
                            publish_label(self.loom.as_ref(), self.as_new),
                        ),
                    ] {
                        let ready = self.can(intent, cx);
                        footer = footer.child(
                            frame::button(kit, label, intent == Intent::Public)
                                .when(!ready, |b| b.opacity(0.4).cursor(CursorStyle::Arrow))
                                .when(ready, |b| {
                                    b.on_click(
                                        cx.listener(move |this, _, _, cx| this.request(intent, cx)),
                                    )
                                }),
                        );
                    }
                }
            }
        } else {
            body = body
                .children(error)
                .child(heading(match self.server {
                    Server::Production => "Sign in to Loom",
                    Server::Canary => "Sign in to Loom canary",
                    #[cfg(debug_assertions)]
                    Server::Local => "Sign in to local Loom",
                }))
                .child(format!(
                    "Sign in with Blockworked to test or publish {}.",
                    self.metadata(cx).0
                ))
                .child("Saving stays local. Signing in opens your browser and uploads nothing.")
                .child("Drafts are private. Only publishing makes a game public.")
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(format!("Server ({label})"))
                        .when(Server::fixed().is_none(), |row| row.child(switch(kit, cx))),
                )
                .when_some(Server::fixed(), |body, _| {
                    body.child(note(&format!("Set by {}.", loom_auth::SERVER_ENV)))
                });
            footer = footer.child(
                frame::button(kit, "Sign in with Blockworked", true).on_click(cx.listener(
                    |this, _, _, cx| {
                        if this.busy.is_none() && this.account.borrow().is_none() {
                            let server = this.server;
                            let (sender, link) = async_channel::bounded::<String>(1);
                            cx.spawn(async move |form, cx| {
                                if let Ok(link) = link.recv().await {
                                    let _ = form.update(cx, |this, cx| {
                                        if this.busy.is_some() {
                                            this.link = Some(link);
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .detach();
                            this.run(
                                "Waiting for your browser…".into(),
                                move || {
                                    loom_auth::sign_in(server, |url| {
                                        let _ = sender.try_send(url.to_owned());
                                    })
                                    .map(Outcome::SignedIn)
                                },
                                cx,
                            );
                        }
                    },
                )),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .child(
                div()
                    .id("loom-fields")
                    .flex_1()
                    .min_h_0()
                    .list_scroll_y(window, cx)
                    .child(body),
            )
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Intent, allowed, fingerprint, publish_label, snapshot, still_current, valid, verify,
        withdraw_prompt,
    };
    use crate::loom_publish::{Release, Status};
    use serde_json::{Value, json};

    fn loom(kind: &str, releases: &[(u64, &str)]) -> Status {
        Status {
            draft: "efecbdf8-24e4-4424-9f84-414c436bc168".into(),
            origin: "https://loom.blockworked.com".into(),
            kind: kind.into(),
            revision: 3,
            releases: releases
                .iter()
                .map(|(revision, state)| Release {
                    id: format!("release-{revision}"),
                    revision: *revision,
                    state: (*state).into(),
                    note: None,
                })
                .collect(),
            checked_at: 0,
        }
    }

    #[test]
    fn withdraw_prompts_say_what_stays_public() {
        let two = loom("game", &[(2, "approved"), (1, "approved")]);
        assert_eq!(
            withdraw_prompt(&two, two.live().unwrap()),
            "Withdraw v2? The game link will open v1 instead."
        );
        let one = loom("game", &[(2, "approved"), (1, "withdrawn")]);
        assert!(withdraw_prompt(&one, one.live().unwrap()).contains("will stop working"));
        let review = loom("app", &[(3, "pending"), (2, "approved")]);
        assert!(
            withdraw_prompt(&review, review.pending().unwrap())
                .starts_with("Withdraw the review of v3? It won't become public.")
        );
    }

    #[test]
    fn publish_button_matches_how_loom_shares_the_project() {
        assert_eq!(publish_label(None, false), "Publish now");
        let public = loom("game", &[(2, "approved")]);
        assert_eq!(publish_label(Some(&public), false), "Publish update");
        assert_eq!(publish_label(Some(&public), true), "Publish now");
        let removed = loom("game", &[(2, "rejected")]);
        assert_eq!(publish_label(Some(&removed), false), "Publish now");
        let app = loom("app", &[]);
        assert_eq!(publish_label(Some(&app), false), "Submit for review");
    }

    #[test]
    fn local_snapshot_round_trip() {
        const CHILD: &str = "BLOCKLOOM_PUBLISH_SNAPSHOT_TEST";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .current_dir(dir.path())
                .env("HOME", dir.path())
                .env("BLOCKLOOM_DATA_DIR", dir.path().join("data"))
                .env(CHILD, "1")
                .args([
                    "--exact",
                    "publish::tests::local_snapshot_round_trip",
                    "--nocapture",
                ])
                .status()
                .unwrap();
            assert!(result.success());
            assert!(dir.path().join("Game/project.blockloom").is_file());
            return;
        }
        let root = std::env::current_dir().unwrap();
        let backend = blockloom_app::Backend::start(blockloom_app::AppHandle::new(|_| {}));
        backend
            .dispatch(
                "create_project",
                json!({"name":"Game","location":root,"mode":"TwoD"}),
            )
            .unwrap();
        let state: Value = serde_json::from_str(&backend.state_json().unwrap()).unwrap();
        let path = root.join("Game");
        let mut args = json!({"id":state["project"]["id"],"path":path,"save":false});
        let before = blockloom_core::sync::read_revision(&path);
        let export = |mut state: Value| {
            let project = blockloom_core::wire::from_wire(state["project"].take()).unwrap();
            fingerprint(&blockloom_app::loom_export::web_copy(&project, Some(&path)).unwrap())
                .unwrap()
        };
        let check = snapshot(&backend, &args).unwrap();
        let session = check["owner"].as_str().unwrap().to_owned();
        still_current(&path, before, &session).unwrap();
        assert!(still_current(&path, before, "someone else").is_err());
        let checked = export(check);
        assert_eq!(blockloom_core::sync::read_revision(&path), before);
        args["save"] = json!(true);
        assert_eq!(export(snapshot(&backend, &args).unwrap()), checked);
        let after = blockloom_core::sync::read_revision(&path);
        assert!(after > before);
        assert!(still_current(&path, before, &session).is_err());
        if std::env::var_os("BLOCKLOOM_TEST_HOSTED").is_some() {
            args["output"] = json!(root.join("web"));
            args["save"] = json!(false);
            let result =
                super::build_snapshot(&backend, &args, snapshot(&backend, &args).unwrap()).unwrap();
            let build = crate::loom_publish::Hosted::open(std::path::Path::new(
                result["dir"].as_str().unwrap(),
            ))
            .unwrap();
            assert_eq!(build.manifest["version"], 1);
        }
        args["id"] = json!("wrong");
        assert!(snapshot(&backend, &args).is_err());
        assert_eq!(blockloom_core::sync::read_revision(&path), after);
        backend.shutdown();
    }

    #[test]
    fn consent_only_authorizes_a_checked_public_release() {
        assert!(allowed(Intent::Private, true, true, false));
        assert!(!allowed(Intent::Public, true, true, false));
        assert!(allowed(Intent::Public, true, true, true));
        for intent in [Intent::Private, Intent::Public] {
            assert!(!allowed(intent, false, true, true));
            assert!(!allowed(intent, true, false, true));
        }
    }

    #[test]
    fn changed_content_invalidates_preflight() {
        let mut game = json!({"scenes":[{"actors":[{"name":"Ball"}]}]});
        let checked = fingerprint(&game).unwrap();
        game["scenes"][0]["actors"][0]["name"] = json!("Ship");
        assert_ne!(checked, fingerprint(&game).unwrap());
    }

    #[test]
    fn metadata_matches_loom_limits() {
        assert!(!valid("   ", ""));
        assert!(!valid("a\nb", ""));
        assert!(valid(&"🪁".repeat(50), &"x".repeat(800)));
        assert!(!valid(&"🪁".repeat(51), ""));
        assert!(!valid("Game", &"x".repeat(801)));
    }

    #[test]
    fn stale_project_or_lost_lock_stops_before_save() {
        let args = json!({"path":"folder","id":"game"});
        let state = json!({"project_path":"folder","project":{"id":"game"},"running":false,
            "sync":{"revision":1,"disk_revision":1,"owns_lock":true,"attached":false,"session":"editor","owner":{"session":"editor"}}});
        verify(&state, &args).unwrap();
        for (path, value) in [
            ("/project_path", json!("other")),
            ("/project/id", json!("other")),
            ("/running", json!(true)),
            ("/sync/attached", json!(true)),
            ("/sync/disk_revision", json!(2)),
            ("/sync/owner/session", json!("other")),
        ] {
            let mut changed = state.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(verify(&changed, &args).is_err());
        }
    }
}

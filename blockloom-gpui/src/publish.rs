//! Only an explicit release request can cross the private draft boundary.
use crate::{
    Editor,
    backend::Command,
    frame,
    loom_auth::{self, Server, Session},
    loom_publish,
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
    Checked([u8; 32], bool),
    Preview(String),
    Release(loom_publish::Draft, u64, String),
    Published(String),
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
    has_release: bool,
    as_new: bool,
    preview: Option<String>,
    published: Option<String>,
    copied: bool,
    // The sign-in link, shown only when the browser didn't open.
    link: Option<String>,
    link_copied: bool,
    error: Option<String>,
    offer_new: bool,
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
            has_release: false,
            as_new: false,
            preview: None,
            published: None,
            copied: false,
            link: None,
            link_copied: false,
            error: None,
            offer_new: false,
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
        self.busy.is_none()
            && self.published.is_none()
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
        let args = json!({"id": self.id, "path": self.path, "token":token, "save":self.committing});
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
            format!("{message} {title} · local revision {revision}…"),
            move || {
                let project = blockloom_core::wire::from_wire(state["project"].take())?;
                let mut copy = blockloom_app::loom_export::web_copy(&project, Some(&path))?;
                copy.sort_all_objects();
                let digest = fingerprint(&copy)?;
                if intent == Intent::Check {
                    return Ok(Outcome::Checked(
                        digest,
                        !as_new && loom_publish::has_public_release(&session, &path)?,
                    ));
                }
                if checked != Some(digest) {
                    return Err("The game changed: check it again before sharing.".into());
                }
                still_current(&path, revision, &owner)?;
                let draft =
                    loom_publish::upload(&session, &path, copy, &title, &description, as_new)?;
                if intent == Intent::Private {
                    return Ok(Outcome::Preview(draft.preview_url));
                }
                Ok(Outcome::Release(draft, revision, owner))
            },
            cx,
        );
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
                self.offer_new |= e.contains("new game") || e.contains("different revision");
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
                self.has_release = false;
                self.error = warning;
                self.account.replace(None);
                self.preview = None;
                self.checked = None;
                self.offer_new = false;
                self.as_new = false;
                self.reset_consent(cx);
            }
            Ok(Outcome::Checked(copy, has_release)) => {
                self.checked = Some(copy);
                self.has_release = has_release;
            }
            Ok(Outcome::Preview(url)) => {
                self.as_new = false;
                self.offer_new = false;
                cx.open_url(&url);
                self.preview = Some(url);
            }
            // A closed or superseded sheet cannot advance a completed upload to public.
            Ok(Outcome::Release(draft, revision, owner)) => {
                self.as_new = false;
                self.offer_new = false;
                let Some(session) = self.account.borrow().clone() else {
                    return;
                };
                let path = self.path.clone();
                self.committing = true;
                self.run(
                    format!(
                        "Publishing {} · Loom revision {}…",
                        self.metadata(cx).0,
                        draft.revision
                    ),
                    move || {
                        still_current(&path, revision, &owner)?;
                        loom_publish::publish(&session, &draft, true).map(Outcome::Published)
                    },
                    cx,
                );
            }
            Ok(Outcome::Published(url)) => self.published = Some(url),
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
            };
            frame::button(kit, text, false)
                .on_click(cx.listener(move |this, _, _, cx| this.switch(other, cx)))
        };
        let mut body = div()
            .id("loom-fields")
            .flex_1()
            .min_h_0()
            .list_scroll_y(window, cx)
            .flex()
            .flex_col()
            .gap_2();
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
                    if self.published.is_some() || self.preview.is_some() {
                        "Done"
                    } else {
                        "Cancel"
                    },
                    false,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismiss))),
            );
        }
        if let Some(error) = &self.error {
            body = body.child(div().text_color(kit.c("danger")).child(error.clone()));
        }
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
                .child(format!(
                    "{} is public. Anyone with the link can play and download the source.",
                    self.metadata(cx).0
                ))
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
        } else if let Some(account) = self.account.borrow().as_ref() {
            body = body.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(format!("{label} · {}", account.name))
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
                    frame::button(kit, "Review for publishing…", true)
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
                    .child(format!("Title · {}/100", title.encode_utf16().count()))
                    .child(self.title.clone())
                    .child(format!(
                        "Description · {}/800",
                        description.encode_utf16().count()
                    ))
                    .child(self.description.clone());
                if !valid(&title, &description) {
                    body =
                        body.child(div().text_color(kit.c("danger")).child(
                            "Enter a one-line title and keep both fields within their limits.",
                        ));
                }
                if self.offer_new && !self.as_new {
                    body = body.child(div().flex().child(
                        frame::button(kit, "Save as a new game…", false).on_click(cx.listener(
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
                    body = body.child(heading("Local project check passed"))
                        .child(note("Save stays local. Test privately saves a draft only you can open and launches it in your browser."))
                        .child(self.consent.clone())
                        .child("This includes scripts, comments, data and unused assets in the Loom copy. Anyone can play and download its source.")
                        .child(format!("Your name, {}, will be public. The game can appear in Discover.",account.name))
                        .child(note("Publishing an update changes what players see at the same game link."));
                    for (intent, label) in [
                        (Intent::Private, "Test privately"),
                        (
                            Intent::Public,
                            if self.has_release && !self.as_new {
                                "Publish update"
                            } else {
                                "Publish now"
                            },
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
                .child(heading(match self.server {
                    Server::Production => "Sign in to Loom",
                    Server::Canary => "Sign in to Loom canary",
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
                        .child(format!("Server · {label}"))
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
            .child(body)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{Intent, allowed, fingerprint, snapshot, still_current, valid, verify};
    use serde_json::{Value, json};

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

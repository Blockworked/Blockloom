//! Studio front end to the offline creature graph and the local review transaction.
mod draft;
mod stage;
mod surfaces;
mod view;
use crate::{Editor, backend::Command, dialogs::Content, frame};
use blockloom_core::creature_kit::{Function, Profile, family::Family, surface::Template};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::Dialog,
};
use draft::Draft;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
    time::Instant,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Parts,
    Action,
    Variation,
    Review,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldId {
    Name,
    Part,
    Seed,
}
enum Request {
    Load(String),
    Template(Template),
    /// Reviews the project as it is now, before a preview of the draft.
    Renew,
    Preview(Value),
    Apply,
}

struct Close;
impl EventEmitter<Close> for Panel {}

pub(super) struct Panel {
    kit: Rc<Kit>,
    commands: Sender<Command>,
    first: FocusHandle,
    inputs: [Entity<StitchControl>; 3],
    draft: Draft,
    page: Page,
    pending: Option<(u64, Request)>,
    review: String,
    /// The project and what it had when the draft began. None before there is a project.
    base: Option<(String, Value)>,
    copy: bool,
    ready: Option<(Value, String, String)>,
    paint: Option<surfaces::Paint>,
    paint_mode: bool,
    template: Template,
    error: String,
    started: Instant,
    stopped: Option<f32>,
    far: bool,
}

fn cancel(commands: &Sender<Command>, review: &str) {
    if !review.is_empty() {
        let _ = commands.send(("creature_kit_cancel", json!({"review":review})));
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        cancel(&self.commands, &self.review);
    }
}

pub(super) fn receive(
    form: Option<&Entity<Panel>>,
    commands: &Sender<Command>,
    id: u64,
    result: Result<Value, String>,
    cx: &mut App,
) {
    if let Some(form) = form
        && form.read(cx).pending.as_ref().is_some_and(|p| p.0 == id)
    {
        form.update(cx, |panel, cx| {
            let (_, request) = panel.pending.take().unwrap();
            let saving = matches!(request, Request::Apply);
            if let Err(error) = result.and_then(|v| panel.finish(request, v, cx)) {
                panel.ready = None;
                if saving {
                    // Back to the draft, where it can be reviewed again.
                    panel.page = Page::Parts;
                }
                panel.error = error;
            }
            cx.notify();
        });
    } else if let Ok(value) = result
        && let Some(review) = value["review"].as_str()
    {
        cancel(commands, review);
    }
}

impl Panel {
    fn new(
        kit: Rc<Kit>,
        commands: Sender<Command>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let first = cx.focus_handle().tab_stop(true);
        let inputs = [
            (FieldId::Name, "Family name", 192.),
            (FieldId::Part, "Part name", 198.),
            (FieldId::Seed, "Seed", 112.),
        ]
        .map(|(id, label, width)| {
            let field = cx.new(|cx| {
                let mut input = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        placeholder_text: label.into(),
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                input.size = Some((width, 31.));
                input.set_accessible_name(Some(label.into()), cx);
                input
            });
            cx.subscribe(&field, move |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Edited(_)) {
                    if this.paint.is_some() {
                        return;
                    }
                    let value = this.text(id, cx);
                    this.edit(cx, |d| match id {
                        FieldId::Name => d.edit(|f, _| {
                            f.name = value;
                            Ok(())
                        }),
                        FieldId::Part => d.part(|p| p.name = value),
                        FieldId::Seed => {
                            d.reject();
                            Ok(())
                        }
                    });
                }
            })
            .detach();
            field
        });
        Self {
            kit,
            commands,
            first,
            inputs,
            draft: Draft::new(Family::blank()),
            page: Page::Parts,
            pending: None,
            review: String::new(),
            base: None,
            copy: false,
            ready: None,
            paint: None,
            paint_mode: false,
            template: Template {
                name: String::new(),
                profile: Profile::Smooth,
                function: Function::Body,
                diameter: 140,
            },
            error: String::new(),
            started: Instant::now(),
            stopped: None,
            far: false,
        }
    }
    fn text(&self, id: FieldId, cx: &App) -> String {
        self.inputs[id as usize]
            .read(cx)
            .text()
            .unwrap_or_default()
            .to_owned()
    }
    fn fill(&self, id: FieldId, value: &str, cx: &mut App) {
        self.inputs[id as usize].update(cx, |input, cx| input.set_text(value, cx));
    }
    fn load_fields(&self, cx: &mut App) {
        let f = &self.draft.family;
        self.fill(FieldId::Name, &f.name, cx);
        self.fill(
            FieldId::Part,
            self.draft
                .focus()
                .map(|p| p.name.as_str())
                .unwrap_or_default(),
            cx,
        );
        self.fill(FieldId::Seed, &f.seed.to_string(), cx);
    }
    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Draft) -> Result<(), String>,
    ) {
        if self.pending.is_some() || self.page == Page::Review {
            return;
        }
        let previous = self.draft.selected;
        self.error = apply(&mut self.draft).err().unwrap_or_default();
        self.ready = None;
        if self.draft.selected != previous {
            self.load_fields(cx);
        }
        cx.notify();
    }
    fn recipe(&self) -> Value {
        match &self.paint {
            Some(p) => json!(&p.book),
            None => json!(&self.draft.family),
        }
    }
    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut args = json!({"_creature_kit":id,"review":self.review});
        let cmd = match &request {
            Request::Template(start) => {
                args = json!({"_creature_kit":id,"expectedProject":"","template":start});
                "creature_kit_status"
            }
            Request::Load(path) => {
                args =
                    json!({"_creature_kit":id,"expectedProject":path,"surfaces":self.paint_mode});
                "creature_kit_status"
            }
            Request::Renew => {
                self.ready = None;
                let project = self.base.as_ref().map(|(project, _)| project);
                args = json!({"_creature_kit":id,"expectedProject":project,"surfaces":self.paint_mode});
                "creature_kit_status"
            }
            Request::Preview(f) => {
                self.ready = None;
                args["family"] = json!(f);
                "creature_kit_preview"
            }
            Request::Apply => {
                let Some((family, token, _)) = &self.ready else {
                    return;
                };
                if *family != self.recipe() {
                    return;
                }
                args["family"] = json!(family);
                args["token"] = json!(token);
                "creature_kit_apply"
            }
        };
        self.error.clear();
        if self.commands.send((cmd, args)).is_ok() {
            self.pending = Some((id, request));
        } else {
            self.error = "Editor stopped: reopen Blockloom".into();
        }
        cx.notify();
    }
    fn finish(
        &mut self,
        request: Request,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let string = |key: &str| {
            value[key]
                .as_str()
                .map(str::to_owned)
                .ok_or("Missing review data: reopen Creature kit")
        };
        match request {
            Request::Renew => {
                // Another panel may have changed the project, but not what this one draws.
                let (_, base) = self
                    .base
                    .as_ref()
                    .ok_or("Missing review data: reopen Creature kit")?;
                if value["family"] != *base {
                    return Err("This creature was changed elsewhere. Your draft is still here: undo that change, or cancel and open it again".into());
                }
                self.review = string("review")?;
                self.request(Request::Preview(self.recipe()), cx);
            }
            Request::Load(_) | Request::Template(_) => {
                self.base = match request {
                    Request::Load(project) if !project.is_empty() => {
                        Some((project, value["family"].clone()))
                    }
                    _ => None,
                };
                self.review = string("review")?;
                self.copy = value["copy"] == true;
                if value["surfaces"] == true {
                    let paint = surfaces::Paint::open(&value)?;
                    self.fill(FieldId::Seed, "25", cx);
                    self.paint = Some(paint);
                    self.fill_slot(cx);
                    return Ok(());
                }
                self.draft = Draft::new(
                    serde_json::from_value(value["family"].clone()).map_err(|e| e.to_string())?,
                );
                self.load_fields(cx);
            }
            Request::Preview(f) => {
                if f != self.recipe() {
                    return Err("Draft changed: review it again".into());
                }
                self.ready = Some((f, string("token")?, string("path")?));
                if let Some(p) = &mut self.paint {
                    p.copied = false;
                    p.cost = value["cost"].clone();
                }
                self.page = Page::Review;
            }
            Request::Apply => {
                self.review.clear();
                cx.emit(Close);
            }
        }
        Ok(())
    }
    pub fn applying(&self) -> bool {
        matches!(self.pending, Some((_, Request::Apply)))
    }
}

pub(super) fn size(window: &Window) -> (f64, f64) {
    let inset = frame::inset(window) * 2.;
    let v = window.viewport_size();
    (
        (f64::from(v.width) - inset - 32.).clamp(360., 1078.),
        (f64::from(v.height) - inset - 116.).clamp(230., 662.),
    )
}

impl Editor {
    pub(super) fn open_creature_kit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_kit(false, window, cx);
    }
    pub(super) fn open_kit(&mut self, surfaces: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.checkout_pending.is_some() {
            return;
        }
        self.focus.focus(window, cx);
        let project = self.state["project_path"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let body = cx.new(|cx| Panel::new(self.kit.clone(), self.commands.clone(), window, cx));
        body.update(cx, |p, _| p.paint_mode = surfaces);
        let (width, content_height) = size(window);
        let spec = Dialog {
            title: if surfaces {
                "Creature surfaces"
            } else {
                "Creature kit"
            }
            .into(),
            width,
            content_height,
            buttons: vec![],
            show_close: true,
        };
        let view = cx.new(|cx| {
            let mut dialog =
                StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx);
            dialog.focus_on_open(body.read(cx).first.clone());
            dialog
        });
        cx.subscribe_in(&body, window, |this, source, _: &Close, window, cx| {
            if this
                .modal
                .as_ref()
                .and_then(crate::dialogs::Modal::creature_kit)
                == Some(source)
            {
                this.dismiss_dialog(window, cx);
            }
        })
        .detach();
        let panel = body.downgrade();
        self.show_dialog(view, Content::CreatureKit(body), window, cx);
        self.sync_detached_windows(cx);
        window.on_next_frame(move |_, cx| {
            let _ = panel.update(cx, |this, cx| this.request(Request::Load(project), cx));
        });
    }
}

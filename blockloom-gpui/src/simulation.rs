//! A project-wide decorative graph edited on the same canvas as materials.
mod document;
mod nodes;
mod preview;
#[cfg(test)]
mod tests;
mod view;

use crate::{
    Editor,
    backend::Command,
    dialogs::Content,
    frame,
    graph_canvas::{GraphCanvas, GraphEvent},
};
use blockloom_core::simulation::{Graph, Preset};
use blockloom_node_canvas::{Canvas, Memo};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::Dialog,
};
use document::Document;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{rc::Rc, sync::mpsc::Sender};

struct Target {
    path: String,
    scene: String,
    original: Option<Graph>,
    three: bool,
}

impl Target {
    fn read(state: &Value) -> Result<Self, String> {
        let project = &state["project"];
        let path = state["project_path"]
            .as_str()
            .ok_or("No project folder: save the project first")?;
        let scene = project["active_scene"]
            .as_str()
            .ok_or("Missing scene: reopen the project")?;
        let original: Option<Graph> = serde_json::from_value(project["simulation"].clone())
            .map_err(|_| "Unknown graph data: open the project with a compatible editor")?;
        if let Some(graph) = &original {
            graph.validate()?;
        }
        Ok(Self {
            path: path.into(),
            scene: scene.into(),
            original,
            three: project["world"]["mode"] == "ThreeD",
        })
    }

    fn draft(&self) -> Graph {
        self.original.clone().unwrap_or_else(|| Graph {
            gpu: false,
            ..Graph::preset(Preset::Fireflies)
        })
    }

    fn edit(&self, graph: Option<&Graph>, token: u64) -> Command {
        (
            "set_simulation",
            json!({
                "path":self.path,"scene":self.scene,"simulation":graph,
                "expected":self.original,"_scene_tool":token
            }),
        )
    }
}

struct Input {
    param: nodes::Param,
    field: Entity<StitchControl>,
    invalid: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    Discard,
    Remove,
}

pub(super) struct Panel {
    kit: Rc<Kit>,
    target: Target,
    commands: Sender<Command>,
    board: Entity<GraphCanvas<Document>>,
    fields: Vec<Input>,
    selected: Option<String>,
    add_at: Option<(f32, f32)>,
    adding: bool,
    source: bool,
    preview: Option<preview::Reference>,
    sample: Option<usize>,
    checking: bool,
    issue: Option<String>,
    error: Option<String>,
    pending: Option<u64>,
    confirm: Option<Confirm>,
}

struct Close;
impl EventEmitter<Close> for Panel {}

impl Editor {
    pub(super) fn open_simulation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let target = match Target::read(&self.state) {
            Ok(target) => target,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let (width, content_height) = Panel::size(window);
        let spec = Dialog {
            title: "Simulation graph".into(),
            width,
            content_height,
            show_close: true,
            buttons: vec![],
        };
        let body = cx.new(|cx| Panel::new(self, target, window, cx));
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        let key = view.entity_id();
        cx.subscribe_in(&body, window, move |this, _, _: &Close, window, cx| {
            if this
                .modal
                .as_ref()
                .is_some_and(|m| m.view.entity_id() == key)
            {
                this.dismiss_dialog(window, cx);
            }
        })
        .detach();
        self.show_dialog(view, Content::Simulation(body), window, cx);
    }
}

impl Panel {
    pub(super) fn size(window: &Window) -> (f64, f64) {
        let inset = 2. * frame::inset(window);
        let size = window.viewport_size();
        (
            (f64::from(size.width) - inset - 32.).clamp(320., 1120.),
            (f64::from(size.height) - inset - 124.).clamp(200., 710.),
        )
    }

    fn new(editor: &Editor, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let graph = target.draft();
        let board = cx.new(|cx| {
            let mut board = GraphCanvas::new(Document::new(graph), editor.kit.clone(), cx);
            board.canvas.reveal(&board.doc.graph.output.to_string());
            board
        });
        cx.subscribe_in(&board, window, |this, _, event: &GraphEvent, window, cx| {
            match event {
                GraphEvent::AddAt(at) => {
                    this.add_at = Some(*at);
                    this.adding = true;
                }
                GraphEvent::Changed => {
                    this.error = None;
                    this.check(cx);
                    this.select(window, cx);
                }
                GraphEvent::Selected(_) | GraphEvent::EditParams(_) => {
                    this.adding = false;
                    this.source = false;
                    this.select(window, cx);
                }
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| this.release(cx)).detach();
        let mut this = Self {
            kit: editor.kit.clone(),
            target,
            commands: editor.commands.clone(),
            board,
            fields: Vec::new(),
            selected: None,
            add_at: None,
            adding: false,
            source: false,
            preview: None,
            sample: None,
            checking: false,
            issue: None,
            error: None,
            pending: None,
            confirm: None,
        };
        this.select(window, cx);
        this.check(cx);
        this
    }

    fn select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let board = self.board.read(cx);
        let selection = board.canvas.selected.clone();
        let params = selection
            .as_deref()
            .and_then(|id| board.doc.node(id))
            .map(|node| nodes::params(node.op))
            .unwrap_or_default();
        if self.selected == selection
            && self
                .fields
                .iter()
                .map(|f| f.param)
                .eq(params.iter().copied())
        {
            return;
        }
        self.selected = selection;
        self.fields.clear();
        for param in params {
            let field = cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        text: param.value.to_string(),
                        ..Default::default()
                    }),
                    self.kit.clone(),
                    window,
                    cx,
                );
                field.size = Some((122., 28.));
                field.set_accessible_name(Some(param.name.into()), cx);
                field
            });
            cx.subscribe(&field, |this, field, event: &ControlEvent, cx| {
                let ControlEvent::Edited(text) = event else {
                    return;
                };
                let Some(id) = this.selected.clone() else {
                    return;
                };
                let Some(input) = this.fields.iter_mut().find(|input| input.field == field) else {
                    return;
                };
                let key = input.param.name;
                match input.param.parse(text) {
                    Ok(value) => {
                        input.invalid = None;
                        input.param.value = value;
                        this.edit(cx, |canvas, doc| {
                            canvas.set_param(doc, &id, key, value.into())
                        });
                    }
                    Err(message) => input.invalid = Some(message),
                }
                cx.notify();
            })
            .detach();
            self.fields.push(Input {
                param,
                field,
                invalid: None,
            });
        }
    }

    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Canvas, &mut Document) -> Result<(), String>,
    ) {
        if self.pending.is_none() && self.confirm.is_none() {
            self.board.update(cx, |board, cx| board.edit(cx, edit));
        }
    }

    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Graph)) {
        self.edit(cx, |canvas, doc| {
            let mut graph = doc.graph.clone();
            edit(&mut graph);
            doc.replace(
                graph,
                Memo {
                    before: canvas.selected.clone(),
                    after: canvas.selected.clone(),
                },
            );
            canvas.refresh(doc);
            Ok(())
        });
    }

    fn preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.adding = false;
        self.edit(cx, |canvas, doc| {
            let mut graph = Graph::preset(preset);
            graph.gpu = doc.graph.gpu;
            graph.fallback = doc.graph.fallback;
            let output = graph.output.to_string();
            doc.replace(
                graph,
                Memo {
                    before: canvas.selected.clone(),
                    after: Some(output.clone()),
                },
            );
            canvas.pending = None;
            canvas.refresh(doc);
            canvas.reveal(&output);
            canvas.fit();
            Ok(())
        });
        cx.notify();
    }

    fn add(&mut self, kind: &str, op: blockloom_core::simulation::Op, cx: &mut Context<Self>) {
        let asked = self.add_at.take();
        self.adding = false;
        self.edit(cx, |canvas, doc| {
            let at = asked.unwrap_or_else(|| {
                let area = canvas.viewport.area();
                doc.placement(op, canvas.selected.as_deref(), (area.x + 24., area.y + 24.))
            });
            let mut fit = canvas.viewport;
            fit.fit(canvas.scene.bounds());
            let was_fit = fit == canvas.viewport;
            canvas.add(doc, kind, at)?;
            if was_fit && asked.is_none() {
                canvas.fit();
            }
            if let Some(id) = canvas.selected.clone() {
                canvas.reveal(&id);
            }
            Ok(())
        });
        cx.notify();
    }

    fn invalid(&self) -> Option<&str> {
        self.fields
            .iter()
            .find_map(|input| input.invalid.as_deref())
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let draft = &self.board.read(cx).doc;
        if self.confirm.is_some() {
            self.confirm = None;
        } else if self.invalid().is_some()
            || self
                .target
                .original
                .as_ref()
                .map_or(draft.revision != 0, |graph| graph != &draft.graph)
        {
            self.confirm = Some(Confirm::Discard);
        } else {
            cx.emit(Close);
        }
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let graph = match self.confirm.take() {
            Some(Confirm::Discard) => {
                cx.emit(Close);
                return;
            }
            Some(Confirm::Remove) => None,
            None => {
                if self.invalid().is_some() || self.preview.is_none() || self.checking {
                    return;
                }
                Some(&self.board.read(cx).doc.graph)
            }
        };
        let token = crate::scene_tools::request_id();
        if self.commands.send(self.target.edit(graph, token)).is_err() {
            self.error = Some("Editor stopped: reopen Blockloom".into());
        } else {
            self.pending = Some(token);
            self.error = None;
        }
        cx.notify();
    }

    pub(super) fn reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if self.pending != Some(token) {
            return;
        }
        self.pending = None;
        match result {
            Ok(_) => cx.emit(Close),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }
}

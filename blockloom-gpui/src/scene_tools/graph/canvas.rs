//! The material panel's node canvas (study 048). The panel edits its graph on
//! the general canvas over a [`MaterialDocument`]. Every edit goes through
//! the document, including the side panel's colour values,
//! output choice and removal, so the draft graph is always a copy of the
//! document's and Apply writes exactly what the document holds.
use super::document::{CHANNELS, MaterialDocument, OUT, kind};
use super::{Draft, Node, ShaderGraph};
use crate::graph_canvas::{GraphCanvas, GraphEvent};
use crate::scene_tools::Form;
use blockloom_node_canvas::{Canvas, CanvasEdit, Endpoint};
use gpui::{prelude::*, *};
use serde_json::json;

/// Space between the selected card and one added after it.
const STEP: f32 = 140.;

pub(super) struct Mounted {
    pub(super) view: Entity<GraphCanvas<MaterialDocument>>,
    /// Where the canvas asked for the next added card, if it did.
    add_at: Option<(f32, f32)>,
    _events: Subscription,
}

/// Copy the document's graph into the draft. Moving a card changes no
/// graph, so it leaves the draft clean.
pub(super) fn sync(draft: &mut Draft, graph: &ShaderGraph) -> bool {
    if draft.graph.as_ref() == Some(graph) {
        return false;
    }
    draft.graph = Some(graph.clone());
    draft.dirty = true;
    true
}

/// Whether the side panel's colour fields no longer show this node. Fields
/// are rebuilt only then, so typing a value keeps its field and focus.
pub(super) fn stale(draft: &Draft, graph: &ShaderGraph, index: usize) -> bool {
    shows(
        draft.selected,
        draft.shown,
        !draft.constants.is_empty(),
        graph,
        index,
    )
}

fn shows(
    selected: usize,
    shown: [f32; 4],
    fields: bool,
    graph: &ShaderGraph,
    index: usize,
) -> bool {
    if index != selected {
        return true;
    }
    match graph.nodes.get(index) {
        Some(Node::Const { color }) => !fields || *color != shown,
        _ => fields,
    }
}

/// Where a card added from the node list goes: where the canvas asked, else
/// below the selected card, else the top of the view.
pub(super) fn place(canvas: &Canvas, asked: Option<(f32, f32)>) -> (f32, f32) {
    if let Some(at) = asked {
        return at;
    }
    if let Some((x, y)) = canvas
        .selected
        .as_deref()
        .and_then(|id| canvas.placement.get(id))
    {
        return (x, y + STEP);
    }
    let area = canvas.viewport.area();
    (area.x + 24., area.y + 24.)
}

impl Form {
    /// Open the canvas on the draft's graph, or close it when there is none.
    /// An open canvas keeps its layout and undo while its graph is still the
    /// draft's.
    pub(super) fn mount_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &mut self.graph;
        let Some(graph) = draft.graph.clone() else {
            draft.canvas = None;
            return;
        };
        if let Some(m) = &draft.canvas
            && m.view.read(cx).doc.graph() == &graph
        {
            return;
        }
        let selected = draft.selected;
        let kit = self.kit.clone();
        let view = cx.new(|cx| {
            let mut board = GraphCanvas::new(MaterialDocument::new(graph), kit, cx);
            if let Some(id) = board.doc.id(selected).cloned() {
                board.canvas.reveal(&id);
            }
            board
        });
        let events = cx.subscribe_in(&view, window, |this, _, event: &GraphEvent, window, cx| {
            this.canvas_event(event, window, cx)
        });
        self.graph.canvas = Some(Mounted {
            view,
            add_at: None,
            _events: events,
        });
    }

    fn canvas_event(&mut self, event: &GraphEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.graph.canvas.as_mut() else {
            return;
        };
        if let GraphEvent::AddAt(at) = event {
            m.add_at = Some(*at);
            self.graph.adding = true;
            cx.notify();
            return;
        }
        let board = m.view.read(cx);
        let graph = board.doc.graph().clone();
        let selected = board
            .canvas
            .selected
            .as_deref()
            .and_then(|id| board.doc.index(id))
            .unwrap_or(graph.output);
        sync(&mut self.graph, &graph);
        if stale(&self.graph, &graph, selected) {
            // Fields that never parsed never reached the document, so
            // dropping them loses nothing.
            self.graph.invalid = [false; 4];
            self.error.clear();
            self.pick_node(selected, window, cx);
        }
        cx.notify();
    }

    /// Run a side panel edit on the canvas, as if made there.
    pub(super) fn on_canvas(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Canvas, &mut MaterialDocument) -> Result<(), String>,
    ) {
        if let Some(m) = &self.graph.canvas {
            m.view.update(cx, |board, cx| board.edit(cx, f));
        }
    }

    /// Set one colour channel of the selected node through the canvas.
    pub(super) fn canvas_channel(&mut self, channel: usize, value: f32, cx: &mut Context<Self>) {
        let index = self.graph.selected;
        self.on_canvas(cx, |canvas, doc| {
            let id = doc.id(index).cloned().ok_or("That card is gone.")?;
            canvas.set_param(doc, &id, CHANNELS[channel], json!(value))
        })
    }

    pub(super) fn canvas_output(&mut self, index: usize, cx: &mut Context<Self>) {
        self.on_canvas(cx, |canvas, doc| {
            let id = doc.id(index).cloned().ok_or("That card is gone.")?;
            let selected = canvas.selected.clone();
            canvas.apply(
                doc,
                CanvasEdit::SetOutputs(vec![Endpoint::new(&id, OUT)]),
                selected,
            )
        })
    }

    pub(super) fn canvas_remove(&mut self, index: usize, cx: &mut Context<Self>) {
        self.on_canvas(cx, |canvas, doc| {
            let id = doc.id(index).cloned().ok_or("That card is gone.")?;
            canvas.apply(doc, CanvasEdit::Remove { id }, None)
        })
    }

    pub(super) fn canvas_add(&mut self, node: &Node, cx: &mut Context<Self>) {
        let Some(m) = self.graph.canvas.as_mut() else {
            return;
        };
        let asked = m.add_at.take();
        self.graph.adding = false;
        self.on_canvas(cx, |canvas, doc| {
            let at = place(canvas, asked);
            canvas.add(doc, kind(node), at)
        })
    }

    pub(super) fn canvas_find(&mut self, index: usize, cx: &mut Context<Self>) {
        self.on_canvas(cx, |canvas, doc| {
            let id = doc.id(index).cloned().ok_or("That card is gone.")?;
            canvas.reveal(&id);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Sheet;
    use super::{Canvas, CanvasEdit, Draft, Endpoint, MaterialDocument, Node, OUT, STEP};
    use super::{ShaderGraph, json, place, shows, sync};
    use blockloom_core::{project::Project, scene::Mode};
    use blockloom_node_canvas::CanvasDocument;

    #[test]
    fn panel_edits_on_the_canvas_reach_what_apply_writes() {
        let mut project = json!(Project::starter("Test", Mode::ThreeD));
        project["actors"] = json!([{"id":"a","name":"Player","components":[]}]);
        let state = json!({"project":project,"selected_actor":"a"});
        let sheet = Sheet::new("editor.material", &state).unwrap();
        let effect = sheet.effect().unwrap();
        let start = effect.starter_graph();
        let mut draft = Draft::default();
        draft.reset(start.clone(), effect);
        let mut doc = MaterialDocument::new(start.clone());
        let mut canvas = Canvas::new(&doc, (800., 600.));
        let id = |doc: &MaterialDocument, i: usize| doc.id(i).cloned().unwrap();

        // Moving a card leaves the draft clean.
        let first = id(&doc, 0);
        canvas
            .apply(
                &mut doc,
                CanvasEdit::Move {
                    id: first,
                    at: (5., 5.),
                },
                None,
            )
            .unwrap();
        assert!(!sync(&mut draft, doc.graph()));
        assert!(!draft.dirty);

        // A colour value, a new card and the output choice all land.
        let at = place(&canvas, None);
        canvas.add(&mut doc, "const", at).unwrap();
        let added = canvas.selected.clone().unwrap();
        canvas
            .set_param(&mut doc, &added, "Green", json!(0.25))
            .unwrap();
        canvas
            .apply(
                &mut doc,
                CanvasEdit::SetOutputs(vec![Endpoint::new(&added, OUT)]),
                None,
            )
            .unwrap();
        assert!(sync(&mut draft, doc.graph()));
        assert!(draft.dirty);
        let graph = draft.graph.clone().unwrap();
        let last = graph.nodes.len() - 1;
        assert_eq!(graph.output, last);
        assert_eq!(
            graph.nodes[last],
            Node::Const {
                color: [1., 0.25, 1., 1.]
            }
        );
        let data = sheet.data().unwrap();
        let (_, args) = draft.command(&sheet, data).unwrap();
        assert_eq!(args["_shader_graph"], json!(doc.graph()));

        // Undo walks the draft back too.
        while canvas.undo(&mut doc) {}
        sync(&mut draft, doc.graph());
        assert_eq!(draft.graph.as_ref(), Some(&start));
    }

    #[test]
    fn a_looping_link_is_refused_and_leaves_the_draft_clean() {
        let graph = ShaderGraph {
            nodes: vec![
                Node::Base,
                Node::Sin { x: 0 },
                Node::Mul { a: 0, b: 1 },
                Node::Time,
            ],
            output: 2,
        };
        let mut draft = Draft::default();
        draft.reset(graph.clone(), Default::default());
        let mut doc = MaterialDocument::new(graph.clone());
        let mut canvas = Canvas::new(&doc, (800., 600.));
        let id = |i: usize| doc.id(i).cloned().unwrap();
        let (mul, sin, time) = (id(2), id(1), id(3));
        let looping = CanvasEdit::Connect {
            from: Endpoint::new(&mul, OUT),
            to: Endpoint::new(&sin, "X"),
        };
        assert!(canvas.apply(&mut doc, looping, None).is_err());
        assert!(!sync(&mut draft, doc.graph()));
        assert!(!draft.dirty);
        let relink = CanvasEdit::Connect {
            from: Endpoint::new(&time, OUT),
            to: Endpoint::new(&sin, "X"),
        };
        canvas.apply(&mut doc, relink, None).unwrap();
        assert!(sync(&mut draft, doc.graph()));
        let edited = draft.graph.unwrap();
        assert_eq!(edited.nodes[1], Node::Sin { x: 3 });
        assert_eq!(edited.output, 2);
        edited.to_wesl_asset().unwrap();
    }

    #[test]
    fn colour_fields_are_rebuilt_only_when_they_no_longer_match() {
        let red = [1., 0., 0., 1.];
        let mut graph = ShaderGraph {
            nodes: vec![Node::Const { color: red }, Node::Base],
            output: 0,
        };
        // Another node, or a constant with no fields yet, needs them built.
        assert!(shows(1, red, true, &graph, 0));
        assert!(shows(0, red, false, &graph, 0));
        // Typing a value the node now holds keeps the fields.
        assert!(!shows(0, red, true, &graph, 0));
        // Undoing a colour change shows the old value again.
        graph.nodes[0] = Node::Const {
            color: [1., 1., 0., 1.],
        };
        assert!(shows(0, red, true, &graph, 0));
        // A node with no values drops leftover fields.
        assert!(shows(1, red, true, &graph, 1));
        assert!(!shows(1, red, false, &graph, 1));
    }

    #[test]
    fn added_cards_go_where_asked_or_below_the_selected_card() {
        let doc = MaterialDocument::new(ShaderGraph {
            nodes: vec![Node::Base],
            output: 0,
        });
        let mut canvas = Canvas::new(&doc, (800., 600.));
        assert_eq!(place(&canvas, Some((3., 4.))), (3., 4.));
        let id = doc.view().cards[0].id.clone();
        canvas.placement.set(&id, (10., 20.));
        canvas.select(Some(id));
        assert_eq!(place(&canvas, None), (10., 20. + STEP));
    }
}

//! Panel `graph` items: a node canvas over a resource field that holds a
//! `GraphDef`, with the owner's nodes as the catalogue. Edits land in the
//! resource's form, so Save writes them like any other field.
use super::{Plugins, rows, text};
use crate::graph_canvas::{GraphCanvas, GraphEvent};
use blockloom_node_canvas::{CanvasDocument, GraphDocument, GraphView, NodeId};
use blockloom_plugin_api::generation::NodeSchema;
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, time::Duration};

/// How long the board waits after an edit before writing the graph into its
/// resource form, so a run of edits serializes once. Saves flush first.
const SETTLE: Duration = Duration::from_millis(120);

/// Board height inside a panel.
const HEIGHT: f32 = 360.;

pub(super) struct Graph {
    pub(super) view: Entity<GraphCanvas<GraphDocument>>,
    /// `owner/resource`, as records name it.
    pub(super) resource: String,
    field: String,
    nodes: Value,
    /// The field value the board last read or wrote.
    written: Value,
    pub(super) params: Option<Entity<StitchPropertyForm>>,
    /// Where a node picked from the list goes, while the list is open.
    pub(super) adding: Option<(f32, f32)>,
    /// A pending write of the graph into the resource form.
    flush: Option<Task<()>>,
    _events: Subscription,
    _params: Option<Subscription>,
}

pub(super) enum Slot {
    Ready(Box<Graph>),
    Broken(String),
}

fn schemas(nodes: &Value) -> Result<Vec<NodeSchema>, String> {
    serde_json::from_value(nodes.clone())
        .map_err(|e| format!("This plugin's nodes can't be read: {e}"))
}

/// A card's values with defaults filled in, as a form reads them. Reads the
/// canvas's own view, since rebuilding one costs milliseconds on big graphs.
fn card_values(view: &GraphView, id: &str) -> Option<(Vec<Value>, Value)> {
    let card = view.card(id)?;
    let fields = card
        .schema
        .params
        .iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .collect();
    let values: Map<String, Value> = card
        .schema
        .params
        .iter()
        .map(|f| (f.name.clone(), card.param(&f.name)))
        .collect();
    Some((fields, Value::Object(values)))
}

impl Plugins {
    /// Rebuild graph boards after panels or records change, keeping a board
    /// whose nodes and field value are what it last saw.
    pub(super) fn load_graphs(&mut self, cx: &mut Context<Self>) {
        let mut previous = std::mem::take(&mut self.panels.graphs);
        let definitions = self.panels.definitions.clone();
        for (i, panel) in definitions.iter().enumerate() {
            let owner = text(&panel["plugin"]);
            for (j, item) in rows(&panel["panel"]["items"]).iter().enumerate() {
                if item["kind"] != "graph" {
                    continue;
                }
                let resource = format!("{owner}/{}", text(&item["resource"]));
                let field = text(&item["field"]).to_owned();
                let Some((_, form, _)) = self.records.resource(&resource) else {
                    continue;
                };
                let value = form.read(cx).form.value[&field].clone();
                let nodes = panel["nodes"].clone();
                let same = |slot: &Slot| match slot {
                    Slot::Ready(g) => {
                        g.resource == resource
                            && g.field == field
                            && g.nodes == nodes
                            && g.written == value
                    }
                    Slot::Broken(_) => false,
                };
                let kept = previous
                    .iter()
                    .find(|(_, slot)| same(slot))
                    .map(|(key, _)| *key)
                    .and_then(|key| previous.remove(&key));
                let slot = match kept {
                    Some(slot) => slot,
                    None => self.new_graph(resource, field, nodes, value, cx),
                };
                self.panels.graphs.insert((i, j), slot);
            }
        }
    }

    fn new_graph(
        &mut self,
        resource: String,
        field: String,
        nodes: Value,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Slot {
        let doc = match schemas(&nodes).and_then(|s| {
            let value = if value.is_null() {
                json!({"nodes": []})
            } else {
                value.clone()
            };
            GraphDocument::from_json(s, &value)
        }) {
            Ok(doc) => doc,
            Err(e) => return Slot::Broken(format!("{resource} {field}: {e}")),
        };
        let kit = self.kit.clone();
        let view = cx.new(|cx| GraphCanvas::new(doc, kit, cx));
        let events = cx.subscribe(&view, |this, source, event: &GraphEvent, cx| {
            this.graph_event(source, event, cx);
        });
        Slot::Ready(Box::new(Graph {
            view,
            resource,
            field,
            nodes,
            written: value,
            params: None,
            adding: None,
            flush: None,
            _events: events,
            _params: None,
        }))
    }

    fn graph_of(&mut self, source: &Entity<GraphCanvas<GraphDocument>>) -> Option<&mut Graph> {
        self.panels.graphs.values_mut().find_map(|slot| match slot {
            Slot::Ready(g) if g.view == *source => Some(&mut **g),
            _ => None,
        })
    }

    fn graph_event(
        &mut self,
        source: Entity<GraphCanvas<GraphDocument>>,
        event: &GraphEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            GraphEvent::Changed => {
                let Some(graph) = self.graph_of(&source) else {
                    return;
                };
                if graph.flush.is_none() {
                    graph.flush = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SETTLE).await;
                        let _ = this.update(cx, |this, cx| this.flush_graphs(cx));
                    }));
                }
                self.graph_params(&source, cx);
            }
            GraphEvent::Selected(_) | GraphEvent::EditParams(_) => {
                self.graph_params(&source, cx);
            }
            GraphEvent::AddAt(at) => {
                let at = *at;
                if let Some(graph) = self.graph_of(&source) {
                    graph.adding = Some(at);
                }
            }
        }
        cx.notify();
    }

    /// Write every board with unwritten edits into its resource form.
    /// Serializing a big graph takes milliseconds, so edits wait for this.
    pub(super) fn flush_graphs(&mut self, cx: &mut Context<Self>) {
        let mut writes = Vec::new();
        for slot in self.panels.graphs.values_mut() {
            let Slot::Ready(graph) = slot else {
                continue;
            };
            if graph.flush.take().is_none() {
                continue;
            }
            let value = graph.view.update(cx, |board, _| board.doc.to_json());
            graph.written = value.clone();
            writes.push((graph.resource.clone(), graph.field.clone(), value));
        }
        for (resource, field, value) in writes {
            if let Some((_, form, _)) = self.records.resource(&resource) {
                form.update(cx, |form, cx| {
                    form.form.value[&field] = value;
                    cx.notify();
                });
            }
        }
    }

    /// Show the selected card's values, rebuilding the form only when its
    /// fields or values differ from the card's.
    fn graph_params(
        &mut self,
        source: &Entity<GraphCanvas<GraphDocument>>,
        cx: &mut Context<Self>,
    ) {
        let board = source.read(cx);
        let wanted = board
            .canvas
            .selected
            .clone()
            .and_then(|id| card_values(&board.canvas.view, &id).map(|v| (id, v)));
        let width = self.records.width - 28.;
        let picker = self.picker.clone();
        let kit = self.kit.clone();
        let Some(graph) = self.graph_of(source) else {
            return;
        };
        let Some((id, (fields, values))) = wanted.filter(|(_, (f, _))| !f.is_empty()) else {
            graph.params = None;
            graph._params = None;
            return;
        };
        if let Some(form) = &graph.params {
            let current = &form.read(cx).form;
            if current.fields == fields && current.value == values {
                return;
            }
        }
        let form =
            cx.new(|_| super::picker::form(&picker, kit, PropertyForm::new(fields, values), width));
        let board = source.downgrade();
        let edits = cx.subscribe(&form, move |_, form, event: &PropertyEvent, cx| {
            let PropertyEvent::Changed(after) = event;
            let id: NodeId = id.clone();
            let after = after.clone();
            form.update(cx, |form, cx| {
                form.form.value = after.clone();
                cx.notify();
            });
            let _ = board.update(cx, |board, cx| {
                board.edit(cx, |canvas, doc| {
                    let Some((_, before)) = card_values(&canvas.view, &id) else {
                        return Ok(());
                    };
                    for (name, value) in after.as_object().into_iter().flatten() {
                        if before.get(name) != Some(value) {
                            canvas.set_param(doc, &id, name, value.clone())?;
                        }
                    }
                    Ok(())
                });
            });
        });
        graph.params = Some(form);
        graph._params = Some(edits);
    }

    fn add_node(
        &mut self,
        source: &Entity<GraphCanvas<GraphDocument>>,
        node: String,
        cx: &mut Context<Self>,
    ) {
        let Some(graph) = self.graph_of(source) else {
            return;
        };
        let Some(at) = graph.adding.take() else {
            return;
        };
        source.update(cx, |board, cx| {
            board.edit(cx, |canvas, doc| canvas.add(doc, &node, at));
        });
        cx.notify();
    }

    /// The board, its node list and the selected card's values.
    pub(super) fn graph_view(&self, key: (usize, usize), title: String, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let row = div().flex().flex_col().gap_2().w_full();
        let graph = match self.panels.graphs.get(&key) {
            Some(Slot::Ready(g)) => g,
            Some(Slot::Broken(e)) => return row.child(self.note(e.clone(), true)),
            None => return row.child(self.note(format!("Cannot edit {title}."), true)),
        };
        let view = graph.view.clone();
        let catalog = view.read(cx).doc.catalog();
        let resource_state = self
            .records
            .resource(&graph.resource)
            .map(|(i, _, c)| (i, c));
        let add = {
            let view = view.clone();
            cx.listener(move |this, _, _, cx| {
                let at = {
                    let c = &view.read(cx).canvas;
                    let a = c.viewport.area();
                    (a.x + a.w / 3., a.y + a.h / 3.)
                };
                if let Some(g) = this.graph_of(&view) {
                    g.adding = if g.adding.is_some() { None } else { Some(at) };
                }
                cx.notify();
            })
        };
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(crate::frame::button(kit, "Add node", false).on_click(add));
        if let Some((index, conflict)) = resource_state {
            if conflict {
                controls = controls
                    .child(crate::frame::button(kit, "Overwrite graph", true).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.write_data(index, false, true, window, cx)
                        }),
                    ))
                    .child(
                        crate::frame::button(kit, "Revert to latest", false).on_click(
                            cx.listener(move |this, _, _, cx| this.revert_data(index, cx)),
                        ),
                    );
            } else {
                controls = controls.child(crate::frame::button(kit, "Save graph", true).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.write_data(index, false, false, window, cx)
                    }),
                ));
            }
        }
        let hover = kit.c("hover");
        let list =
            graph.adding.map(|_| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(catalog.into_iter().enumerate().map(|(k, schema)| {
                        let view = view.clone();
                        let name = schema.name.clone();
                        div()
                            .id(("graph-node", k))
                            .role(Role::Button)
                            .tab_index(0)
                            .aria_label(format!("Add {}", schema.title))
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(kit.c("border"))
                            .bg(kit.c("panelRaised"))
                            .hover(move |s| s.bg(hover))
                            .cursor_pointer()
                            .child(schema.title.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_node(&view, name.clone(), cx)
                            }))
                    }))
            });
        row.child(super::view::heading(title))
            .child(div().w_full().h(px(HEIGHT)).child(view))
            .child(controls)
            .children(list)
            .children(graph.params.clone())
    }
}

/// Graph boards by panel and item index.
pub(super) type Graphs = HashMap<(usize, usize), Slot>;

#[cfg(test)]
mod tests {
    use super::{CanvasDocument, GraphDocument, card_values, schemas};
    use serde_json::json;

    #[test]
    fn a_selected_card_shows_its_values_with_defaults() {
        let nodes = json!([{
            "name": "noise",
            "title": "Noise",
            "params": [
                {"name": "scale", "type": "number", "default": 4},
                {"name": "seed", "type": "int", "default": 1}
            ],
            "outputs": [{"name": "out", "type": "number"}]
        }]);
        let graph = json!({"nodes": [{"id": "a", "node": "noise", "params": {"seed": 9}}]});
        let doc = GraphDocument::from_json(schemas(&nodes).unwrap(), &graph).unwrap();
        let view = doc.view();
        let (fields, values) = card_values(&view, "a").unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0]["name"], "scale");
        assert_eq!(values, json!({"scale": 4, "seed": 9}));
        assert!(card_values(&view, "b").is_none());
    }

    #[test]
    fn unreadable_nodes_say_so() {
        let error = schemas(&json!([{"title": "No name"}])).unwrap_err();
        assert!(
            error.starts_with("This plugin's nodes can't be read"),
            "{error}"
        );
    }
}

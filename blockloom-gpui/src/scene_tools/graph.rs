//! Node editing keeps the graph valid after every wiring change. Its output
//! becomes a fresh project asset only when the material is applied. The
//! graph is edited on the general node canvas (study 048).
mod canvas;
pub(crate) mod document;
mod preview;
mod surface;
pub(super) use surface::Preview;
pub(crate) mod storage;

use super::{Form, model::Sheet};
use crate::frame;
use blockloom_core::material::{GraphEffect, GraphNode as Node, ShaderGraph};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_view::controls::{Control, Field};
use document::CHANNELS;
use gpui::{prelude::*, *};
use serde_json::{Value, json};

pub(super) const TITLE: &str = "Node graph";

fn title(node: &Node) -> &'static str {
    match node {
        Node::Base => "Base",
        Node::Time => "Time",
        Node::Secondary => "Secondary",
        Node::Uv => "UV",
        Node::Speed => "Speed",
        Node::Strength => "Strength",
        Node::Const { .. } => "Constant",
        Node::X { .. } => "X",
        Node::Y { .. } => "Y",
        Node::Add { .. } => "Add",
        Node::Mul { .. } => "Multiply",
        Node::Sin { .. } => "Sine",
        Node::Step { .. } => "Step",
        Node::Dot { .. } => "Dot",
        Node::Fract { .. } => "Fraction",
        Node::Smoothstep { .. } => "Smoothstep",
        Node::Mix { .. } => "Mix",
    }
}
fn palette(x: usize, base: usize) -> [Node; 17] {
    use Node::*;
    [
        Base,
        Secondary,
        Uv,
        Time,
        Speed,
        Strength,
        Const { color: [1.; 4] },
        X { x },
        Y { x },
        Sin { x },
        Fract { x },
        Add { a: x, b: base },
        Mul { a: x, b: base },
        Mix {
            a: x,
            b: base,
            t: base,
        },
        Dot { a: x, b: base },
        Step { edge: base, x },
        Smoothstep { lo: base, hi: x, x },
    ]
}
fn inputs(node: &mut Node) -> Vec<(&'static str, &mut usize)> {
    match node {
        Node::Add { a, b } | Node::Mul { a, b } | Node::Dot { a, b } => vec![("A", a), ("B", b)],
        Node::Mix { a, b, t } => vec![("A", a), ("B", b), ("Amount", t)],
        Node::Step { edge, x } => vec![("Edge", edge), ("X", x)],
        Node::Smoothstep { lo, hi, x } => vec![("Low", lo), ("High", hi), ("X", x)],
        Node::X { x } | Node::Y { x } | Node::Fract { x } | Node::Sin { x } => vec![("X", x)],
        _ => vec![],
    }
}
fn connect(
    graph: &mut ShaderGraph,
    selected: usize,
    slot: usize,
    source: usize,
) -> Result<bool, String> {
    let mut candidate = graph.clone();
    let node = candidate.nodes.get_mut(selected).ok_or("Select a node.")?;
    let mut ports = inputs(node);
    let (_, input) = ports.get_mut(slot).ok_or("Choose an input.")?;
    if **input == source {
        return Ok(false);
    }
    **input = source;
    candidate
        .validate()
        .map_err(|_| "That link would create a loop. Choose another source.")?;
    *graph = candidate;
    Ok(true)
}

fn remove(graph: &mut ShaderGraph, id: usize) -> Result<(), String> {
    if graph.output == id {
        return Err("Choose another output before removing this node.".into());
    }
    if graph.nodes.iter().any(|n| n.refs().contains(&id)) {
        return Err("Other nodes still use this one. Change their inputs first.".into());
    }
    graph.nodes.remove(id);
    for node in &mut graph.nodes {
        for (_, port) in inputs(node) {
            if *port > id {
                *port -= 1
            }
        }
    }
    if graph.output > id {
        graph.output -= 1
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Draft {
    graph: Option<ShaderGraph>,
    effect: GraphEffect,

    selected: usize,
    adding: bool,
    constants: Vec<Entity<StitchControl>>,
    invalid: [bool; 4],
    pub(super) dirty: bool,
    notice: String,
    canvas: Option<canvas::Mounted>,
    /// The colour the constant fields were built for, with edits since.
    shown: [f32; 4],
}

impl Sheet {
    fn effect(&self) -> Result<GraphEffect, String> {
        let mut data = self.prepared();
        for (page, values) in self.pages.iter().zip(&self.drafts) {
            for (field, value) in page.fields.iter().zip(values) {
                if field.path.starts_with("/_effect/settings/") {
                    let slot = data
                        .pointer_mut(&field.path)
                        .ok_or("Reopen the shader settings.")?;
                    *slot = field.parse(value, slot)?;
                }
            }
        }
        serde_json::from_value(data["_effect"]["settings"].take()).map_err(|e| e.to_string())
    }
}

impl Draft {
    pub(super) fn command(
        &self,
        sheet: &Sheet,
        mut data: Value,
    ) -> Result<crate::backend::Command, String> {
        let graph = self.graph.as_ref().ok_or("Choose a shader graph.")?;
        graph.validate()?;
        let effect = sheet.effect()?;
        if self.effect.source != effect.source {
            return Err(
                "The WESL path changed. Reset the node graph before switching files.".into(),
            );
        }
        data["material"]["shader"] = json!(effect);
        let (name, mut args) = sheet.write_command(data);
        args["_shader_graph"] = json!(graph);
        Ok((name, args))
    }

    pub(super) fn valid(&self) -> bool {
        !self.invalid.contains(&true)
    }

    fn reset(&mut self, graph: ShaderGraph, effect: GraphEffect) {
        let selected = graph.output;
        *self = Self {
            graph: Some(graph),
            selected,
            effect,
            ..Default::default()
        };
    }
}

impl Form {
    pub(super) fn load_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let effect = match self.sheet.effect() {
            Ok(effect) => effect,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        self.load_preview(cx);
        if !self.graph.dirty {
            let graph = if effect.source.is_empty() {
                effect.starter_graph()
            } else {
                match storage::load(&self.folder, &effect.source) {
                    Ok(g) => g,
                    Err(e) => {
                        self.graph = Draft {
                            effect,
                            notice: e,
                            ..Default::default()
                        };
                        return;
                    }
                }
            };
            self.graph.reset(graph, effect);
        } else if self.graph.effect.source == effect.source {
            self.graph.effect = effect;
        }
        let index = self.graph.selected;
        self.pick_node(index, window, cx);
        self.mount_canvas(window, cx);
    }

    fn pick_node(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &mut self.graph;
        let Some(graph) = draft.graph.as_mut() else {
            return;
        };
        if !draft.invalid.contains(&true) {
            draft.selected = id;
            draft.adding = false;
            draft.constants.clear();
            self.error.clear();
            if let Node::Const { color } = graph.nodes[id] {
                draft.shown = color;
                for (i, value) in color.into_iter().enumerate() {
                    let field = cx.new(|cx| {
                        let mut f = StitchControl::new(
                            Control::Field(Field {
                                text: value.to_string(),
                                enabled: true,
                                ..Default::default()
                            }),
                            self.kit.clone(),
                            window,
                            cx,
                        );
                        f.size = Some((72., 28.));
                        f.set_accessible_name(
                            Some(["Red", "Green", "Blue", "Alpha"][i].into()),
                            cx,
                        );
                        f
                    });
                    cx.subscribe(&field, move |this, field, event: &ControlEvent, cx| {
                        let ControlEvent::Edited(value) = event else {
                            return;
                        };
                        if this.graph.constants.get(i) != Some(&field) {
                            return;
                        }
                        let parsed = value.trim().parse::<f32>().ok().filter(|v| v.is_finite());
                        if let Some(v) = parsed {
                            this.graph.invalid[i] = false;
                            this.graph.shown[i] = v;
                        }
                        match parsed {
                            // The canvas reports the change back.
                            Some(v) => this.canvas_channel(i, v, cx),
                            None => this.graph.invalid[i] = true,
                        }
                        let draft = &this.graph;
                        this.error = if draft.valid() {
                            String::new()
                        } else {
                            "Enter a finite number for each channel.".into()
                        };
                        cx.notify();
                    })
                    .detach();
                    draft.constants.push(field);
                }
            }
        }
        cx.notify();
    }

    fn fresh_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.sheet.effect() {
            Ok(effect) => {
                self.graph.reset(effect.starter_graph(), effect);
                self.graph.dirty = true;
                self.pick_node(self.graph.selected, window, cx);
                self.mount_canvas(window, cx);
            }
            Err(e) => self.error = e,
        }
        cx.notify();
    }
}

impl Form {
    pub(super) fn graph_panel(&self, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let kit = &self.kit;
        let draft = &self.graph;
        let small = |text| {
            frame::button(kit, text, false)
                .h(px(27.))
                .px_2()
                .text_size(px(12.))
        };
        let column = || div().flex().flex_col().flex_none().gap_2();
        let dim = |text: String| {
            div()
                .text_size(px(12.))
                .text_color(kit.c("textDim"))
                .child(text)
        };
        let Some(graph) = &draft.graph else {
            return column()
                .child(dim(draft.notice.clone()))
                .child(dim(
                    "Start a new graph to keep the original file and create a separate shader."
                        .into(),
                ))
                .child(
                    small("New graph")
                        .on_click(cx.listener(|this, _, window, cx| this.fresh_graph(window, cx))),
                );
        };
        let mut bar = div().flex().flex_wrap().items_center().gap_1().child(
            small(if draft.adding { "Back" } else { "Add node" }).on_click(cx.listener(
                |this, _, _, cx| {
                    if this.graph.valid() {
                        this.graph.adding = !this.graph.adding;
                        this.error.clear();
                        cx.notify();
                    }
                },
            )),
        );
        if draft.dirty || !draft.valid() {
            bar = bar.child(
                small("Reset graph").on_click(cx.listener(|this, _, window, cx| {
                    this.graph = Draft::default();
                    this.error.clear();
                    this.load_graph(window, cx);
                    cx.notify();
                })),
            );
        } else if draft.effect.source.is_empty() && !draft.adding {
            bar = bar.child(
                small("Export graph").on_click(cx.listener(|this, _, _, cx| {
                    this.graph.dirty = true;
                    cx.notify();
                })),
            );
        }
        if !draft.adding {
            bar = bar.child(small("Find output").on_click(cx.listener(|this, _, _, cx| {
                if let Some(output) = this.graph.graph.as_ref().map(|g| g.output) {
                    this.canvas_find(output, cx);
                }
            })));
        }
        let mut root = column().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(preview::preview(
                    graph,
                    &draft.effect,
                    self.preview.surface.clone(),
                ))
                .child(
                    column()
                        .max_w_full()
                        .child(dim(format!(
                            "Output  #{}  {}",
                            graph.output + 1,
                            title(&graph.nodes[graph.output])
                        )))
                        .child(bar),
                ),
        );
        if draft.adding {
            let mut list = div().flex().flex_wrap().gap_1();
            for node in palette(0, 0) {
                list = list.child(small(title(&node)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.canvas_add(&node, cx);
                        cx.notify();
                    },
                )));
            }
            return root
                .child(dim(
                    "New operations read the output and the base colour. Relink them on the canvas."
                        .into(),
                ))
                .child(list);
        }
        if draft.dirty {
            root = root.child(dim(
                "Applying creates a new WESL file and enables the effect.".into(),
            ));
        }
        root = root.child(dim(self.preview.caption().into()));
        let current = draft.selected;
        let mut nodes = div()
            .id("shader-canvas")
            .h(px(304.))
            .flex_1()
            .min_w(px(152.));
        if let Some(m) = &draft.canvas {
            nodes = nodes.child(m.view.clone());
        }
        let mut panel = column()
            .w(px(174.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "#{}  {}",
                current + 1,
                title(&graph.nodes[current])
            )));
        for (label, src) in inputs(&mut graph.nodes[current].clone()) {
            panel = panel.child(dim(format!(
                "{label} ← #{} {}",
                *src + 1,
                title(&graph.nodes[*src])
            )));
        }
        if !draft.constants.is_empty() {
            let mut row = div().flex().flex_wrap().gap_1();
            for (i, field) in draft.constants.iter().enumerate() {
                row = row.child(
                    column()
                        .gap_0()
                        .child(dim(CHANNELS[i].into()))
                        .child(field.clone()),
                );
            }
            panel = panel.child(row);
        }
        if current != graph.output {
            panel = panel
                .child(
                    small("Use as output").on_click(cx.listener(move |this, _, _, cx| {
                        this.error.clear();
                        this.canvas_output(current, cx);
                    })),
                )
                .child(
                    small("Remove node").on_click(cx.listener(move |this, _, _, cx| {
                        this.error.clear();
                        this.canvas_remove(current, cx);
                    })),
                );
        } else {
            panel = panel.child(dim("Surface output".into()));
        }
        panel = panel.child(dim(
            "Drag from a card's output to an input to link them. Ctrl+Z undoes, A adds.".into(),
        ));
        root.child(
            div()
                .flex()
                .when(self.width < 690., |row| row.flex_col())
                .gap_2()
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .when(self.width >= 690., |d| d.flex_1())
                        .child(nodes),
                )
                .child(panel),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, GraphEffect, Node, ShaderGraph, Sheet, connect, inputs, palette, remove};
    use blockloom_core::{project::Project, scene::Mode};
    use serde_json::json;

    #[test]
    fn applying_writes_the_graph_and_refuses_a_missing_graph_or_changed_wesl_path() {
        let mut project = json!(Project::starter("Test", Mode::ThreeD));
        project["actors"] = json!([{"id":"a","name":"Player","components":[]}]);
        let state = json!({"project":project,"selected_actor":"a"});
        let sheet = Sheet::new("editor.material", &state).unwrap();
        let effect = sheet.effect().unwrap();
        let data = || sheet.data().unwrap();
        let mut draft = Draft::default();
        assert_eq!(
            draft.command(&sheet, data()).unwrap_err(),
            "Choose a shader graph."
        );
        draft.reset(effect.starter_graph(), effect.clone());
        let (_, args) = draft.command(&sheet, data()).unwrap();
        assert_eq!(
            serde_json::to_string(&args["_shader_graph"]).unwrap(),
            serde_json::to_string(&effect.starter_graph()).unwrap()
        );
        draft.effect.source = "assets/other.wesl".into();
        assert!(
            draft
                .command(&sheet, data())
                .unwrap_err()
                .contains("WESL path changed")
        );
    }

    #[test]
    fn wires_reject_cycles_and_reindex_the_remaining_connections() {
        let mut g = GraphEffect::default().starter_graph();
        g.nodes.extend([
            Node::Time,
            Node::Uv,
            Node::X { x: 2 },
            Node::Mul { a: 0, b: 3 },
        ]);
        g.output = 4;
        assert!(connect(&mut g, 3, 0, 4).is_err());
        assert_eq!(g.nodes[3].refs(), vec![2]);
        assert!(remove(&mut g, 3).is_err());
        assert!(remove(&mut g, 4).is_err());
        remove(&mut g, 1).unwrap();
        assert_eq!(g.output, 3);
        assert_eq!(g.nodes[3].refs(), vec![0, 2]);
        connect(&mut g, 3, 1, 1).unwrap();
        assert_eq!(g.nodes[3].refs(), vec![0, 1]);
        g.to_wesl_asset().unwrap();
    }
    #[test]
    fn ports_and_references_match_for_every_node() {
        for mut n in palette(1, 0) {
            let refs = n.refs();
            assert_eq!(
                inputs(&mut n)
                    .iter()
                    .map(|(_, input)| **input)
                    .collect::<Vec<_>>(),
                refs
            );
        }
    }
}

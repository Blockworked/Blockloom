//! Node editing keeps the graph valid after every wiring change. Its output
//! becomes a fresh project asset only when the material is applied.
mod preview;
mod surface;
pub(super) use surface::Preview;
pub(crate) mod storage;

use super::{Form, model::Sheet};
use crate::frame;
use blockloom_core::material::{GraphEffect, GraphNode as Node, ShaderGraph};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_view::controls::{Control, Field};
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
) -> Result<(), String> {
    let mut candidate = graph.clone();
    let node = candidate.nodes.get_mut(selected).ok_or("Select a node.")?;
    let mut ports = inputs(node);
    *ports.get_mut(slot).ok_or("Choose an input.")?.1 = source;
    candidate
        .validate()
        .map_err(|_| "That link would create a loop. Choose another source.")?;
    *graph = candidate;
    Ok(())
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
    port: Option<usize>,
    adding: bool,
    constants: Vec<Entity<StitchControl>>,
    invalid: [bool; 4],
    pub(super) dirty: bool,
    notice: String,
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
        self.graph.port = None;
        let index = self.graph.selected;
        self.pick_node(index, window, cx);
    }

    fn pick_node(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &mut self.graph;
        let Some(graph) = draft.graph.as_mut() else {
            return;
        };
        if let Some(port) = draft.port {
            match connect(graph, draft.selected, port, id) {
                Ok(()) => {
                    draft.port = None;
                    draft.dirty = true;
                    self.error.clear();
                }
                Err(e) => self.error = e,
            }
            cx.notify();
            return;
        }
        if !draft.invalid.contains(&true) {
            draft.selected = id;
            draft.adding = false;
            draft.constants.clear();
            self.error.clear();
            if let Node::Const { color } = graph.nodes[id] {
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
                        let draft = &mut this.graph;
                        if draft.constants.get(i) != Some(&field) {
                            return;
                        }
                        let Some(g) = draft.graph.as_mut() else {
                            return;
                        };
                        let Node::Const { color } = &mut g.nodes[draft.selected] else {
                            return;
                        };
                        if let Some(v) = value.trim().parse::<f32>().ok().filter(|v| v.is_finite())
                        {
                            color[i] = v;
                            draft.invalid[i] = false;
                            draft.dirty = true;
                        } else {
                            draft.invalid[i] = true;
                        }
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
            }
            Err(e) => self.error = e,
        }
        cx.notify();
    }
}

impl Form {
    pub(super) fn graph_panel(&self, cx: &Context<Self>) -> Div {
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
                        this.graph.port = None;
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
                    this.graph.port = None;
                    this.graph.dirty = true;
                    cx.notify();
                })),
            );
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
            for node in palette(draft.selected, graph.output) {
                list = list.child(small(title(&node)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let Some(graph) = this.graph.graph.as_mut() else {
                            return;
                        };
                        if graph.nodes.len() >= 128 {
                            this.error = "A graph supports up to 128 nodes.".into();
                            cx.notify();
                            return;
                        }
                        let index = graph.nodes.len();
                        graph.nodes.push(node.clone());
                        this.graph.dirty = true;
                        this.pick_node(index, window, cx);
                    },
                )));
            }
            return root
                .child(dim(
                    "New operations use the selected node as their first input.".into(),
                ))
                .child(list);
        }
        if draft.dirty {
            root = root.child(dim(
                "Applying creates a new WESL file and enables the effect.".into(),
            ));
        }
        root = root.child(dim(self.preview.caption().into()));
        let mut nodes = div()
            .id("shader-nodes")
            .h(px(216.))
            .flex_1()
            .min_w(px(152.))
            .overflow_y_scroll();
        let current = draft.selected;
        for (index, n) in graph.nodes.iter().enumerate() {
            let hover = kit.c("hover");
            let active = index == current;
            let inputs = n
                .refs()
                .iter()
                .map(|source| format!("#{}", source + 1))
                .collect::<Vec<_>>()
                .join(", ");
            nodes = nodes.child(
                div()
                    .id(("shader-node", index))
                    .flex()
                    .items_center()
                    .gap_1()
                    .mb_1()
                    .p_1()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .bg(kit.c(if active { "selection" } else { "panelRaised" }))
                    .when(!active, |d| d.hover(move |s| s.bg(hover)))
                    .child(
                        div()
                            .text_color(kit.c("accent"))
                            .text_size(px(12.))
                            .child(format!("#{}", index + 1)),
                    )
                    .child(div().flex_1().truncate().child(title(n)))
                    .when(!inputs.is_empty(), |d| d.child(dim(format!("← {inputs}"))))
                    .when(index == graph.output, |d| {
                        d.child(frame::icon(kit, "check", 14., "accent"))
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.pick_node(index, window, cx)),
                    ),
            );
        }
        let mut panel = column()
            .w(px(174.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "#{}  {}",
                current + 1,
                title(&graph.nodes[current])
            )));
        if draft.port.is_some() {
            panel = panel
                .child(dim("Choose a source node from the list.".into()))
                .child(small("Cancel link").on_click(cx.listener(|this, _, _, cx| {
                    this.graph.port = None;
                    this.error.clear();
                    cx.notify();
                })));
        } else {
            for (slot, (label, src)) in inputs(&mut graph.nodes[current].clone())
                .into_iter()
                .enumerate()
            {
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(small(label).on_click(cx.listener(move |this, _, _, cx| {
                            this.graph.port = Some(slot);
                            cx.notify();
                        })))
                        .child(dim(format!(
                            "← #{} {}",
                            *src + 1,
                            title(&graph.nodes[*src])
                        ))),
                );
            }
            if !draft.constants.is_empty() {
                let mut row = div().flex().flex_wrap().gap_1();
                for (i, field) in draft.constants.iter().enumerate() {
                    row = row.child(
                        column()
                            .gap_0()
                            .child(dim(["Red", "Green", "Blue", "Alpha"][i].into()))
                            .child(field.clone()),
                    );
                }
                panel = panel.child(row);
            }
            if current != graph.output {
                panel = panel.child(small("Use as output").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(g) = this.graph.graph.as_mut() {
                            g.output = current;
                            this.graph.dirty = true;
                            this.error.clear();
                            cx.notify();
                        }
                    },
                )));
                panel = panel.child(small("Remove node").on_click(cx.listener(
                    move |this, _, window, cx| {
                        let Some(graph) = this.graph.graph.as_mut() else {
                            return;
                        };
                        match remove(graph, current) {
                            Ok(()) => {
                                let next = graph.output;
                                this.graph.dirty = true;
                                this.graph.invalid = [false; 4];
                                this.pick_node(next, window, cx);
                            }
                            Err(e) => this.error = e,
                        }
                        cx.notify();
                    },
                )));
            } else {
                panel = panel.child(dim("Surface output".into()));
            }
        }
        root.child(div().flex().flex_wrap().gap_2().child(nodes).child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::{GraphEffect, Node, connect, inputs, palette, remove};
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

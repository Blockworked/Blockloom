//! Stage the active scene's coverage strokes until Project settings is applied.
mod draft;
#[cfg(test)]
mod tests;
mod tile;

use super::{Input, control, field, spec};
use crate::{backend::Command, frame};
use blockloom_core::cloud_layers::{Brush, CloudLayer, MAX_LAYERS, PaintTool};
use blockstitch_gpui::controls::{ControlEvent, Kit};
use draft::{Layer, source_field};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

pub(super) struct Panel {
    kit: Rc<Kit>,
    root: PathBuf,
    initial: Result<Vec<CloudLayer>, String>,
    layers: Vec<Layer>,
    index: usize,
    inputs: Vec<Input>,
    width: f64,
    tool: PaintTool,
    controls: [Input; 3],
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    hover: Option<[f32; 2]>,
    image: Option<Arc<RenderImage>>,
    dirty: bool,
    loading: Option<Task<()>>,
    error: String,
}

const LABELS: [&str; 3] = ["Radius (%)", "Strength (%)", "Falloff (%)"];
fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2().flex_none()
}

impl Panel {
    pub fn new(
        kit: Rc<Kit>,
        project: &Value,
        root: PathBuf,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = draft::read(project);
        let layers = initial.iter().flatten().cloned().map(Layer::new).collect();
        let controls = std::array::from_fn(|i| {
            control(
                kit.clone(),
                field(["5", "50", "70"][i], ""),
                LABELS[i],
                74.,
                window,
                cx,
            )
        });
        cx.on_release(|panel, cx| {
            if let Some(old) = panel.image.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        Self {
            kit,
            root,
            initial,
            layers,
            index: 0,
            inputs: vec![],
            width,
            tool: PaintTool::Cloud,
            controls,
            bounds: Default::default(),
            dragging: false,
            hover: None,
            image: None,
            dirty: true,
            loading: None,
            error: String::new(),
        }
    }

    pub fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        self.hover = None;
        if self.inputs.is_empty() {
            self.select(self.index, window, cx);
        }
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.index = index;
        self.inputs.clear();
        self.dragging = false;
        self.hover = None;
        self.loading = None;
        self.error.clear();
        self.dirty = true;
        cx.notify();
        let Some(layer) = self.layers.get(index) else {
            return;
        };
        for (id, item) in layer.fields.iter().enumerate() {
            let width = if item.key == "enabled" {
                46.
            } else if self.width > 340. {
                self.width - 146.
            } else {
                self.width
            };
            let width = if matches!(item.key.as_str(), "flow_map" | "coverage_texture") {
                width - 94.
            } else {
                width
            };
            let input = control(self.kit.clone(), spec(item), &item.label, width, window, cx);
            cx.subscribe(&input, move |this, source, ev: &ControlEvent, cx| {
                if this.inputs.get(id) != Some(&source) {
                    return;
                }
                let layer = &mut this.layers[this.index];
                let item = &mut layer.fields[id];
                match ev {
                    ControlEvent::Toggled(v) => item.draft = v.to_string(),
                    ControlEvent::Edited(v) => item.draft = v.clone(),
                    _ => return,
                }
                if layer.strokes.is_empty() && (source_field(&item.key) || layer.pixels.is_none()) {
                    layer.pixels = None;
                    this.reload(cx);
                }
                cx.notify();
            })
            .detach();
            self.inputs.push(input);
        }
        if layer.pixels.is_none() {
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = None;
        self.dirty = true;
        self.error.clear();
        let index = self.index;
        let data = match self.layers[index].data() {
            Ok(v) => v,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let root = self.root.clone();
        self.loading = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move { draft::load(&root, &data) })
                .await;
            let _ = panel.update(cx, |this, cx| {
                if this.index != index {
                    return;
                }
                match result {
                    Ok(pixels) => this.layers[index].pixels = Some(pixels),
                    Err(e) => this.error = e,
                }
                this.dirty = true;
                cx.notify();
            });
        }));
    }

    fn brush(&self, cx: &App) -> Result<Brush, String> {
        let value = |i: usize, lo: f32, hi: f32| {
            self.controls[i]
                .read(cx)
                .text()
                .unwrap_or_default()
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| (lo..=hi).contains(v))
                .ok_or_else(|| format!("{} must be between {lo} and {hi}.", LABELS[i]))
        };
        Ok(Brush {
            tool: self.tool,
            radius: value(0, 0.1, 50.)? / 100.,
            strength: value(1, 0., 100.)? / 100.,
            falloff: value(2, 0., 100.)? / 100.,
        })
    }

    pub fn commands(&self, project: &Value) -> Result<Vec<Command>, String> {
        let Ok(initial) = &self.initial else {
            return Ok(vec![]);
        };
        draft::commands(initial, &self.layers, project, &self.root)
    }

    fn choose_image(&mut self, id: usize, cx: &mut Context<Self>) {
        let input = self.inputs[id].clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a project image".into()),
        });
        cx.spawn(async move |panel, cx| {
            let picked = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = panel.update(cx, |this, cx| {
                if this.inputs.get(id) != Some(&input) {
                    return;
                }
                let path = match picked {
                    Ok(Some(mut paths)) => match paths.pop() {
                        Some(p) => p,
                        None => return,
                    },
                    Ok(None) => return,
                    Err(e) => {
                        this.error = e;
                        cx.notify();
                        return;
                    }
                };
                let layer = &mut this.layers[this.index];
                let item = &mut layer.fields[id];
                let coverage = item.key == "coverage_texture";
                if coverage && !layer.strokes.is_empty() {
                    return;
                }
                let Some(relative) = path
                    .strip_prefix(&this.root)
                    .ok()
                    .and_then(|p| p.to_str())
                    .and_then(blockloom_core::assets::normalize)
                else {
                    this.error = "Choose an image inside the project folder.".into();
                    cx.notify();
                    return;
                };
                input.update(cx, |c, cx| c.set_text(&relative, cx));
                item.draft = relative;
                this.error.clear();
                if coverage {
                    layer.pixels = None;
                    this.reload(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn properties(&self, layer: &Layer, cx: &Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_2().flex_none();
        let pending = !layer.strokes.is_empty();
        for (id, (input, item)) in self.inputs.iter().zip(&layer.fields).enumerate() {
            if pending && source_field(&item.key) {
                continue;
            }
            if let Some(title) = match item.key.as_str() {
                "enabled" => Some("Layer"),
                "tint" => Some("Light and color"),
                "scroll.0" => Some("Motion"),
                _ => None,
            } {
                body = body.child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child(title));
            }
            let line = row()
                .id(("cloud-property", id))
                .child(div().w(px(136.)).child(item.label.clone()))
                .child(input.clone());
            if matches!(item.key.as_str(), "flow_map" | "coverage_texture") {
                let browse = frame::button(&self.kit, "Browse…", false)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_image(id, cx)));
                body = body.child(line.child(browse));
                body = body.child(
                    div()
                        .text_color(self.kit.c("textDim"))
                        .text_size(px(12.))
                        .child(if item.key == "flow_map" {
                            "Project image path. Leave blank for no flow."
                        } else {
                            "Project image path. Leave blank for noise from the seed."
                        }),
                );
            } else {
                body = body.child(line);
            }
        }
        body
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_image(window, cx);
        let kit = &self.kit;
        let mut body = div().flex().flex_col().w_full().flex_none().gap_2();
        if let Err(e) = &self.initial {
            return body.child(div().text_color(kit.c("danger")).child(e.clone()));
        }
        let mut tabs = row();
        for (i, label) in ["Layer 1", "Layer 2", "Layer 3", "Layer 4"]
            .into_iter()
            .take(self.layers.len())
            .enumerate()
        {
            tabs = tabs.child(
                frame::button(kit, label, i == self.index)
                    .h(px(30.))
                    .on_click(cx.listener(move |this, _, w, cx| this.select(i, w, cx))),
            );
        }
        if self.layers.len() < MAX_LAYERS {
            tabs = tabs.child(
                frame::button(kit, "Add layer", self.layers.is_empty())
                    .h(px(30.))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let n = this.layers.len();
                        if n < MAX_LAYERS {
                            this.layers.push(Layer::new(CloudLayer {
                                seed: n as u32 + 1,
                                altitude: 8000. - 2000. * n as f32,
                                ..Default::default()
                            }));
                            this.select(n, w, cx);
                        }
                    })),
            );
        }
        body = body.child(tabs);
        let Some(layer) = self.layers.get(self.index) else {
            return body.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child("Add up to four layers above or below volumetric clouds."),
            );
        };
        let mut tools = row();
        for (name, tool) in [
            ("Cloud", PaintTool::Cloud),
            ("Eraser", PaintTool::Eraser),
            ("Blur", PaintTool::Blur),
            ("Advect", PaintTool::Advect),
        ] {
            tools = tools.child(
                frame::button(kit, name, self.tool == tool)
                    .h(px(30.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tool = tool;
                        cx.notify();
                    })),
            );
        }
        let mut options = div().flex_none().flex().flex_col().gap_2();
        for (label, input) in LABELS.iter().zip(&self.controls) {
            options = options.child(
                row()
                    .child(div().w(px(88.)).child(*label))
                    .child(input.clone()),
            );
        }
        let hint = match self.tool {
            PaintTool::Cloud => "Paint more cloud.",
            PaintTool::Eraser => "Clear the sky.",
            PaintTool::Blur => "Soften sharp edges.",
            PaintTool::Advect => "Drag to smear clouds.",
        };
        options = options.child(
            div()
                .text_size(px(12.))
                .text_color(kit.c("textDim"))
                .child(hint),
        );
        if layer.can_undo() {
            options = options.child(frame::button(kit, "Undo stroke", false).on_click(
                cx.listener(|this, _, _, cx| {
                    this.layers[this.index].undo();
                    this.dirty = true;
                    this.error.clear();
                    cx.notify();
                }),
            ));
        }
        if !layer.strokes.is_empty() {
            options = options.child(div().text_size(px(12.)).text_color(kit.c("textDim")).child(
                format!(
                    "{} unsaved {}",
                    layer.strokes.len(),
                    if layer.strokes.len() == 1 {
                        "stroke"
                    } else {
                        "strokes"
                    }
                ),
            ));
        }
        body = body.child(tools).child(
            row()
                .items_start()
                .gap_4()
                .child(self.tile(cx))
                .child(options),
        );
        if !self.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(self.error.clone()))
        }
        body.child(self.properties(layer, cx)).child(
            row().child(
                frame::button(kit, "Remove layer", false)
                    .text_color(kit.c("danger"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.layers.remove(this.index);
                        this.select(this.index.min(this.layers.len().saturating_sub(1)), w, cx);
                    })),
            ),
        )
    }
}

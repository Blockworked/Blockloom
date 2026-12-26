//! Edit vector layers over transparency or a locked image in Assets.
mod document;
mod edit;
mod stage;
mod ui;

use super::{ArtEvent, field};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Control, Slider};
use document::{Background, Board, Kind, color};
use edit::{Change, Edit, Tool};
use gpui::{prelude::*, *};
use serde_json::Value;
use stage::Stage;
use std::{rc::Rc, sync::Arc};

type Input = Entity<StitchControl>;

pub(super) fn validate(source: &Value) -> Result<(), String> {
    Board::load(Some(source.clone()), None)
        .map(|_| ())
        .map_err(String::from)
}

pub(super) struct Drawing {
    kit: Rc<Kit>,
    focus: FocusHandle,
    name: Input,
    export_folder: std::path::PathBuf,
    initial_name: String,
    existing: bool,
    use_on_actor: bool,
    dimensions: [Input; 2],
    values: [Input; 2],
    sliders: [Input; 2],
    hex: Input,
    fill: bool,
    shown_layer: Option<usize>,
    layer_scroll: UniformListScrollHandle,
    sample_from: Tool,
    edit: Edit,
    background: Option<Arc<Background>>,
    stage: Stage,
    error: Option<&'static str>,
    discard: bool,
    exporting: Option<Task<()>>,
    fatal: Option<&'static str>,
}

impl EventEmitter<ArtEvent> for Drawing {}
impl Focusable for Drawing {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn text(input: &Input, cx: &App) -> String {
    input.read(cx).text().unwrap_or_default().trim().to_owned()
}

fn set(input: &Input, value: &str, cx: &mut App) {
    if input.read(cx).text().as_deref() != Some(value) {
        input.update(cx, |c, cx| c.set_text(value, cx));
    }
}

impl Drawing {
    pub(super) fn new(
        file: super::art_file::Loaded,
        use_on_actor: bool,
        kit: Rc<Kit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = file.name;
        let export_folder = file.target.root.join(&file.target.folder);
        let existing = file.source.is_some();
        let (board, background, fatal) = match Board::load(file.source, file.background) {
            Ok((board, background)) => (board, background, None),
            Err(e) => (Board::default(), None, Some(e)),
        };
        let name_field = cx.new(|cx| field(kit.clone(), "Drawing name", 200., window, cx));
        set(&name_field, &name, cx);
        cx.subscribe(&name_field, |_, _, _: &ControlEvent, cx| cx.notify())
            .detach();
        let dimensions = std::array::from_fn(|i| {
            let label = ["Canvas width", "Canvas height"][i];
            let input = cx.new(|cx| field(kit.clone(), label, 56., window, cx));
            cx.subscribe(&input, |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Accepted = event {
                    this.resize(cx);
                }
            })
            .detach();
            input
        });
        let labels = ["Stroke width", "Opacity"];
        let values = std::array::from_fn(|i| {
            let input = cx.new(|cx| field(kit.clone(), labels[i], 50., window, cx));
            cx.subscribe(
                &input,
                move |this, _, event: &ControlEvent, cx| match event {
                    ControlEvent::Edited(s) => {
                        this.set_number(i, s.trim().parse().unwrap_or(0.), cx);
                    }
                    ControlEvent::Accepted | ControlEvent::EditingFinished => this.sync_style(cx),
                    _ => {}
                },
            )
            .detach();
            input
        });
        let sliders = std::array::from_fn(|i| {
            let slider = cx.new(|cx| {
                let mut input = StitchControl::new(
                    Control::Slider(Slider {
                        from: 1.,
                        to: [256., 100.][i],
                        step_size: 1.,
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                input.size = Some((138., 26.));
                input.set_accessible_name(Some(labels[i].into()), cx);
                input
            });
            cx.subscribe(&slider, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Moved(n) = event {
                    this.set_number(i, *n as f32, cx);
                    this.sync_style(cx);
                }
            })
            .detach();
            slider
        });
        let hex = cx.new(|cx| field(kit.clone(), "Hex color", 116., window, cx));
        cx.subscribe(&hex, |this, _, event: &ControlEvent, cx| match event {
            ControlEvent::Edited(s) => {
                let value = s.trim();
                let value = if value.starts_with('#') {
                    value.to_owned()
                } else {
                    format!("#{value}")
                };
                if color(&value).is_some() {
                    this.apply_color(Some(value), cx);
                } else {
                    this.error = Some("Invalid color: enter six hex digits, like #4C97FF.");
                    cx.notify();
                }
            }
            ControlEvent::Accepted | ControlEvent::EditingFinished => this.sync_style(cx),
            _ => {}
        })
        .detach();
        let mut drawing = Self {
            kit,
            focus: cx.focus_handle(),
            name: name_field,
            export_folder,
            initial_name: name,
            existing,
            use_on_actor,
            dimensions,
            values,
            sliders,
            hex,
            fill: false,
            shown_layer: None,
            layer_scroll: UniformListScrollHandle::new(),
            sample_from: Tool::Draw(Kind::Brush),
            edit: Edit::new(board),
            background,
            stage: Stage::default(),
            error: None,
            discard: false,
            exporting: None,
            fatal,
        };
        drawing.sync_dimensions(cx);
        drawing.sync_style(cx);
        drawing
    }

    fn blocked(&self) -> bool {
        self.fatal.is_some() || self.exporting.is_some() || self.discard
    }

    fn sync_dimensions(&self, cx: &mut App) {
        let board = &self.edit.current.board;
        set(&self.dimensions[0], &board.width.to_string(), cx);
        set(&self.dimensions[1], &board.height.to_string(), cx);
    }

    fn requested_size(&self, cx: &App) -> [u32; 2] {
        self.dimensions
            .each_ref()
            .map(|i| text(i, cx).parse().unwrap_or(0))
    }

    fn pending_size(&self, cx: &App) -> bool {
        let board = &self.edit.current.board;
        self.background.is_none() && self.requested_size(cx) != [board.width, board.height]
    }

    fn resize(&mut self, cx: &mut Context<Self>) {
        if self.background.is_some() || self.blocked() {
            return;
        }
        let [w, h] = self.requested_size(cx);
        self.error = self.edit.resize(w, h).err();
        if self.error.is_none() {
            self.stage.fit();
            self.sync_style(cx);
            self.sync_dimensions(cx);
        }
        cx.notify();
    }

    fn sync_style(&mut self, cx: &mut Context<Self>) {
        if self.edit.current.selected != self.shown_layer {
            self.shown_layer = self.edit.current.selected;
            if let Some(i) = self.shown_layer {
                self.fill = self.edit.style().fill.is_some();
                let row = self.edit.current.board.shapes.len() - 1 - i;
                self.layer_scroll
                    .scroll_to_item(row, ScrollStrategy::Nearest);
            }
        }
        self.fill &= self.edit.can_fill();
        let style = self.edit.style();
        let selected = if self.fill {
            &style.fill
        } else {
            &style.stroke
        };
        set(&self.hex, selected.as_deref().unwrap_or_default(), cx);
        for (i, n) in [style.width, style.opacity * 100.].into_iter().enumerate() {
            set(
                &self.values[i],
                &((n * 100.).round() / 100.).to_string(),
                cx,
            );
            self.sliders[i].update(cx, |c, cx| {
                if let Control::Slider(s) = &mut c.control {
                    s.set_value(n.into());
                    cx.notify();
                }
            });
        }
        cx.notify();
    }

    fn set_number(&mut self, i: usize, n: f32, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        let mut style = self.edit.style().clone();
        let change = if i == 0 && (1.0..=256.).contains(&n) {
            style.width = n;
            Change::Width
        } else if i == 1 && (1.0..=100.).contains(&n) {
            style.opacity = n / 100.;
            Change::Opacity
        } else {
            self.error = Some(if i == 0 {
                "Invalid stroke: enter 1 to 256 px."
            } else {
                "Invalid opacity: enter 1 to 100%."
            });
            cx.notify();
            return;
        };
        self.error = None;
        self.edit.set_style(style, Some(change));
        cx.notify();
    }

    fn apply_color(&mut self, color: Option<String>, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        let mut style = self.edit.style().clone();
        if self.fill {
            style.fill = color;
        } else {
            style.stroke = color;
        }
        if style.stroke.is_none() && (!self.edit.can_fill() || style.fill.is_none()) {
            self.error = Some("Invisible shape: keep a fill or a stroke.");
            cx.notify();
            return;
        }
        self.error = None;
        self.edit.set_style(style, None);
        self.sync_style(cx);
    }

    fn finish_polygon(&mut self, cx: &mut Context<Self>) -> bool {
        if self.edit.corners.is_empty() {
            return true;
        }
        self.error = self.edit.finish_polygon().err();
        self.sync_style(cx);
        self.error.is_none()
    }

    fn choose(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if !self.finish_polygon(cx) {
            return;
        }
        self.error = None;
        if tool == Tool::Sample && self.edit.tool != Tool::Sample {
            self.sample_from = self.edit.tool;
        }
        self.edit.choose(tool);
        if let Tool::Draw(kind) = tool {
            self.fill = kind.can_fill();
        }
        self.sync_style(cx);
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        self.error = None;
        let before = (
            self.edit.current.board.width,
            self.edit.current.board.height,
        );
        self.edit.history(redo);
        if before
            != (
                self.edit.current.board.width,
                self.edit.current.board.height,
            )
        {
            self.stage.fit();
        }
        self.sync_dimensions(cx);
        self.sync_style(cx);
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.exporting.is_some() {
            return;
        }
        if !self.edit.corners.is_empty() {
            self.edit.corners.clear();
            self.error = None;
        } else if self.edit.cancel_drag() {
            self.sync_style(cx);
        } else if self.discard {
            self.discard = false;
        } else if self.edit.dirty()
            || self.pending_size(cx)
            || text(&self.name, cx) != self.initial_name
        {
            self.discard = true;
        } else {
            cx.emit(ArtEvent::Close);
        }
        cx.notify();
    }

    fn prepare_save(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if self.blocked() || self.edit.dragging() || !self.finish_polygon(cx) {
            return None;
        }
        let name = text(&self.name, cx);
        if !blockloom_core::assets::is_valid_name(&name) {
            self.error = Some("Invalid name: enter a file name without slashes or a leading dot.");
            cx.notify();
            return None;
        }
        if self.pending_size(cx) {
            self.resize(cx);
            if self.error.is_some() {
                return None;
            }
        }
        self.error = None;
        Some(name)
    }

    fn export_svg(&mut self, cx: &mut Context<Self>) {
        let Some(mut name) = self.prepare_save(cx) else {
            return;
        };
        if !name.to_ascii_lowercase().ends_with(".svg") {
            name.push_str(".svg");
        }
        let picker = cx.prompt_for_new_path(&self.export_folder, Some(&name));
        let board = self.edit.current.board.as_ref().clone();
        let background = self.background.clone();
        self.exporting = Some(cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(path)))
                    if path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("svg")) =>
                {
                    cx.background_executor()
                        .spawn(async move {
                            let svg = board.svg(background.as_deref())?;
                            blockloom_core::files::write_atomic(&path, svg).map_err(
                                |_| "Could not export SVG: check write access and free space.",
                            )
                        })
                        .await
                }
                Ok(Ok(Some(_))) => Err("Invalid file extension: choose a name ending in .svg."),
                Ok(Ok(None)) => Ok(()),
                _ => Err("File picker unavailable: try exporting the drawing again."),
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = None;
                this.error = result.err();
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.prepare_save(cx) else {
            return;
        };
        let board = self.edit.current.board.as_ref().clone();
        let background = self.background.clone();
        let export = cx
            .background_executor()
            .spawn(async move { board.export(background.as_deref()) });
        self.exporting = Some(cx.spawn(async move |this, cx| {
            let result = export.await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = None;
                match result {
                    Ok((source, bytes)) => cx.emit(ArtEvent::Save {
                        name,
                        source,
                        bytes,
                    }),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        if key == "escape" {
            self.cancel(cx);
        } else if self.blocked() || self.edit.dragging() {
            return;
        } else if ctrl && key == "s" {
            self.save(cx);
        } else if self
            .dimensions
            .iter()
            .chain(&self.values)
            .chain([&self.name, &self.hex])
            .any(|input| input.focus_handle(cx).is_focused(window))
        {
            return;
        } else if ctrl {
            match key {
                "z" => self.history(mods.shift, cx),
                "y" => self.history(true, cx),
                "d" => {
                    self.error = self.edit.duplicate().err();
                    self.sync_style(cx);
                }
                "0" => self.stage.fit(),
                _ => return,
            }
        } else {
            let step = if mods.shift { 10. } else { 1. };
            match key {
                "v" => self.choose(Tool::Select, cx),
                "b" => self.choose(Tool::Draw(Kind::Brush), cx),
                "r" => self.choose(Tool::Draw(Kind::Rect), cx),
                "o" => self.choose(Tool::Draw(Kind::Ellipse), cx),
                "l" => self.choose(Tool::Draw(Kind::Line), cx),
                "p" => self.choose(Tool::Draw(Kind::Polygon), cx),
                "a" => self.choose(Tool::Reshape, cx),
                "enter" if !self.edit.corners.is_empty() => {
                    self.finish_polygon(cx);
                }
                "i" => self.choose(Tool::Sample, cx),
                "e" => self.choose(Tool::Erase, cx),
                "h" => self.choose(Tool::Pan, cx),
                "delete" | "backspace" => {
                    self.error = None;
                    self.edit.remove();
                    self.sync_style(cx);
                }
                "left" => self.edit.nudge([-step, 0.]),
                "right" => self.edit.nudge([step, 0.]),
                "up" => self.edit.nudge([0., -step]),
                "down" => self.edit.nudge([0., step]),
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests;

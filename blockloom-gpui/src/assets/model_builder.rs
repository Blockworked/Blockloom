//! Author a small model in Assets without changing the project until Save.
mod geometry;
mod glb;
mod preview;
mod ui;

use super::{ArtEvent, field};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use geometry::{COLORS, LIMIT, Model, Part, Shape};
use glam::{Vec2, Vec3};
use gpui::{prelude::*, *};
use preview::{Camera, Preview};
use serde_json::Value;
use std::rc::Rc;

pub(super) fn source(bytes: &[u8]) -> Option<Value> {
    glb::read(bytes)
}

pub(super) fn thumbnail(bytes: &[u8]) -> Option<std::sync::Arc<RenderImage>> {
    let model = Model::read(source(bytes)?)?;
    Some(preview::thumbnail(&model))
}

#[derive(Clone)]
struct Draft {
    model: Model,
    selected: usize,
}

impl Draft {
    fn part(&self) -> &Part {
        &self.model.parts[self.selected]
    }

    fn append(&mut self, kind: Option<Shape>) {
        let mut part = kind.map_or_else(
            || self.part().clone(),
            |kind| Part::new(kind, COLORS[self.model.parts.len() % COLORS.len()]),
        );
        let step = (self.part().size + part.size) * 0.5;
        let mut at = self.part().position;
        'search: for distance in 1..=LIMIT {
            for axis in 0..3 {
                for sign in [1., -1.] {
                    let mut candidate = self.part().position;
                    candidate[axis] += step[axis] * sign * distance as f32;
                    candidate[axis] = (candidate[axis] * 100.).round() / 100.;
                    if candidate[axis].abs() <= 100.
                        && self
                            .model
                            .parts
                            .iter()
                            .all(|p| (p.position - candidate).abs().max_element() >= 0.005)
                    {
                        at = candidate;
                        break 'search;
                    }
                }
            }
        }
        part.position = at;
        self.selected = self.model.parts.len();
        self.model.parts.push(part);
    }
}

enum Gesture {
    Orbit(Option<usize>),
    Move(Vec3),
    Pan,
}

struct Drag {
    start: Point<Pixels>,
    camera: Camera,
    gesture: Gesture,
    changed: bool,
}

type Input = Entity<StitchControl>;
const GROUPS: [&str; 3] = ["Position", "Size", "Rotation"];
const AXES: [&str; 3] = ["X", "Y", "Z"];

pub(super) struct ModelBuilder {
    kit: Rc<Kit>,
    focus: FocusHandle,
    name: Input,
    initial_name: String,
    existing: bool,
    use_on_actor: bool,
    initial: Model,
    inputs: [Input; 10],
    draft: Draft,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    typing: Option<usize>,
    camera: Camera,
    preview: Preview,
    move_mode: bool,
    drag: Option<Drag>,
    invalid: Option<&'static str>,
    discard: bool,
}

impl EventEmitter<ArtEvent> for ModelBuilder {}

impl Focusable for ModelBuilder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn text(input: &Input, cx: &App) -> String {
    input.read(cx).text().unwrap_or_default().trim().to_owned()
}

impl ModelBuilder {
    pub(super) fn new(
        file: super::art_file::Loaded,
        use_on_actor: bool,
        kit: Rc<Kit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = file.name;
        let existing = file.source.is_some();
        let model = file.source.and_then(Model::read).unwrap_or_default();
        let name_input = cx.new(|cx| {
            let mut input = field(kit.clone(), "Model name", 200., window, cx);
            input.set_text(&name, cx);
            input
        });
        cx.subscribe(&name_input, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(_) = event {
                this.discard = false;
                cx.notify();
            }
        })
        .detach();
        let inputs = std::array::from_fn(|i| {
            let (label, width) = if i == 9 {
                ("Hex color".into(), 108.)
            } else {
                (format!("{} {}", GROUPS[i / 3], AXES[i % 3]), 69.)
            };
            let input = cx.new(|cx| field(kit.clone(), &label, width, window, cx));
            cx.subscribe(
                &input,
                move |this, _, event: &ControlEvent, cx| match event {
                    ControlEvent::Edited(_) => this.edit(i, cx),
                    ControlEvent::Accepted | ControlEvent::EditingFinished => {
                        this.typing = None;
                        cx.notify();
                    }
                    _ => {}
                },
            )
            .detach();
            input
        });
        cx.on_release(|this, cx| this.preview.release(cx)).detach();
        let builder = Self {
            kit,
            focus: cx.focus_handle(),
            name: name_input,
            initial_name: name,
            existing,
            use_on_actor,
            initial: model.clone(),
            inputs,
            camera: Camera::new(&model),
            draft: Draft { model, selected: 0 },
            undo: vec![],
            redo: vec![],
            typing: None,
            preview: Preview::default(),
            move_mode: false,
            drag: None,
            invalid: None,
            discard: false,
        };
        builder.sync_fields(cx);
        builder
    }

    fn sync_fields(&self, cx: &mut App) {
        let part = self.draft.part();
        let values = [part.position, part.size, part.rotation];
        for (i, input) in self.inputs.iter().enumerate() {
            let value = if i == 9 {
                part.color.clone()
            } else {
                values[i / 3][i % 3].to_string()
            };
            if input.read(cx).text().as_deref() != Some(value.as_str()) {
                input.update(cx, |input, cx| input.set_text(&value, cx));
            }
        }
    }

    fn read_fields(&self, cx: &App) -> Result<Part, &'static str> {
        let mut part = self.draft.part().clone();
        for (group, slots) in [&mut part.position, &mut part.size, &mut part.rotation]
            .into_iter()
            .enumerate()
        {
            for axis in 0..3 {
                slots[axis] = text(&self.inputs[group * 3 + axis], cx)
                    .parse::<f32>()
                    .map_err(|_| "Incomplete transform: enter a number for each axis.")?;
            }
        }
        let value = text(&self.inputs[9], cx);
        part.color = if value.starts_with('#') {
            value
        } else {
            format!("#{value}")
        };
        part.validate()?;
        Ok(part)
    }

    fn edit(&mut self, i: usize, cx: &mut Context<Self>) {
        self.discard = false;
        match self.read_fields(cx) {
            Err(error) => self.invalid = Some(error),
            Ok(part) => {
                self.invalid = None;
                if &part != self.draft.part() {
                    if self.typing != Some(i) {
                        self.checkpoint();
                        self.typing = Some(i);
                    }
                    self.draft.model.parts[self.draft.selected] = part;
                    if i < 9 {
                        self.camera.fit(&self.draft.model);
                    }
                }
            }
        }
        cx.notify();
    }

    fn checkpoint(&mut self) {
        if self.undo.len() >= 100 {
            self.undo.remove(0);
        }
        self.undo.push(self.draft.clone());
        self.redo.clear();
        self.typing = None;
        self.discard = false;
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        self.typing = None;
        self.invalid = None;
        self.discard = false;
        self.camera.fit(&self.draft.model);
        self.sync_fields(cx);
        cx.notify();
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.invalid.is_none() {
            let (from, to) = if redo {
                (&mut self.redo, &mut self.undo)
            } else {
                (&mut self.undo, &mut self.redo)
            };
            let Some(next) = from.pop() else { return };
            to.push(std::mem::replace(&mut self.draft, next));
        }
        self.changed(cx);
    }

    fn append(&mut self, kind: Option<Shape>, cx: &mut Context<Self>) {
        if self.invalid.is_some() || self.draft.model.parts.len() >= LIMIT {
            return;
        }
        self.checkpoint();
        self.draft.append(kind);
        self.changed(cx);
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.invalid.is_some() || self.draft.model.parts.len() <= 1 {
            return;
        }
        self.checkpoint();
        self.draft.model.parts.remove(self.draft.selected);
        self.draft.selected = self.draft.selected.min(self.draft.model.parts.len() - 1);
        self.changed(cx);
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.draft.model.parts.len() || self.invalid.is_some() {
            return;
        }
        self.draft.selected = i;
        self.typing = None;
        self.discard = false;
        self.sync_fields(cx);
        cx.notify();
    }

    fn press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.invalid.is_some() {
            return;
        }
        let hit = self.preview.pick(e.position);
        let gesture = if e.modifiers.shift {
            Gesture::Pan
        } else if self.move_mode
            && let Some(i) = hit
        {
            self.select(i, cx);
            Gesture::Move(self.draft.part().position)
        } else {
            Gesture::Orbit(hit)
        };
        self.drag = Some(Drag {
            start: e.position,
            camera: self.camera,
            gesture,
            changed: false,
        });
        cx.stop_propagation();
    }

    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.finish_drag(drag, cx);
            return;
        }
        let delta = e.position - drag.start;
        let by = Vec2::new(delta.x.into(), delta.y.into());
        if by.length() >= 2. || drag.changed {
            match drag.gesture {
                Gesture::Move(origin) => {
                    self.draft.model.parts[self.draft.selected].position =
                        drag.camera.moved_part(origin, self.preview.size(), by);
                    self.sync_fields(cx);
                }
                Gesture::Pan => {
                    self.camera = drag.camera.pan(self.preview.size(), by);
                }
                Gesture::Orbit(_) => {
                    self.camera.yaw = (drag.camera.yaw - by.x * 0.5) % 360.;
                    self.camera.pitch = (drag.camera.pitch + by.y * 0.5).clamp(-90., 90.);
                }
            }
            drag.changed = true;
            cx.notify();
        }
        self.drag = Some(drag);
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            self.finish_drag(drag, cx);
        }
    }

    fn finish_drag(&mut self, drag: Drag, cx: &mut Context<Self>) {
        match drag.gesture {
            Gesture::Orbit(Some(i)) if !drag.changed => self.select(i, cx),
            Gesture::Move(start) if self.draft.part().position != start => {
                let end = self.draft.part().position;
                self.draft.model.parts[self.draft.selected].position = start;
                self.checkpoint();
                self.draft.model.parts[self.draft.selected].position = end;
            }
            _ => {}
        }
        cx.notify();
    }

    fn zoom(&mut self, scale: f32, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            return;
        }
        self.camera.zoom = (self.camera.zoom * scale).clamp(0.15, 16.);
        cx.notify();
    }

    fn stem(&self, cx: &App) -> String {
        let mut name = text(&self.name, cx);
        if name.to_ascii_lowercase().ends_with(".glb") {
            name.truncate(name.len() - 4);
        }
        name
    }
    fn valid_name(&self, cx: &App) -> bool {
        let name = self.stem(cx);
        name.len() <= 224 && blockloom_core::assets::is_valid_name(&name)
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            self.camera = drag.camera;
            if let Gesture::Move(position) = drag.gesture {
                self.draft.model.parts[self.draft.selected].position = position;
                self.sync_fields(cx);
            }
        } else if self.discard {
            self.discard = false;
        } else if self.invalid.is_some()
            || self.draft.model != self.initial
            || self.stem(cx) != self.initial_name
        {
            self.discard = true;
        } else {
            cx.emit(ArtEvent::Close);
        }
        cx.notify();
    }

    fn save(&self, cx: &mut Context<Self>) {
        if self.invalid.is_none() && self.valid_name(cx) {
            let (source, bytes) = glb::encode(&self.draft.model);
            cx.emit(ArtEvent::Save {
                name: text(&self.name, cx),
                source,
                bytes,
            });
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.discard || self.drag.is_some() {
            return;
        }
        let chord = crate::shortcuts::chord(&e.keystroke);
        let key = chord.as_str();
        match key {
            "Ctrl+S" => self.save(cx),
            "Ctrl+Z" => self.history(false, cx),
            "Ctrl+Shift+Z" | "Ctrl+Y" => self.history(true, cx),
            "Ctrl+D" => self.append(None, cx),
            "Ctrl+0" => {
                self.camera = Camera::new(&self.draft.model);
                cx.notify();
            }
            "M" | "O" if self.focus.is_focused(window) => {
                self.move_mode = key == "M";
                cx.notify();
            }
            "Up" | "Down" | "Shift+Up" | "Shift+Down" => {
                let Some(i) = self.inputs[..9]
                    .iter()
                    .position(|f| f.focus_handle(cx).is_focused(window))
                else {
                    return;
                };
                let Ok(value) = text(&self.inputs[i], cx).parse::<f32>() else {
                    return;
                };
                let (step, low, high) =
                    [(0.1, -100., 100.), (0.1, 0.01, 100.), (5., -360., 360.)][i / 3];
                let step = if e.keystroke.modifiers.shift {
                    step * 10.
                } else {
                    step
                };
                let value = value + if key.ends_with("Up") { step } else { -step };
                let value = (value.clamp(low, high) * 1000.).round() / 1000.;
                self.inputs[i].update(cx, |f, cx| f.set_text(&value.to_string(), cx));
                self.edit(i, cx);
            }
            "Delete" | "Backspace" if self.focus.is_focused(window) => self.delete(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn adding_next_to_an_old_selection_avoids_hiding_existing_parts() {
        let mut draft = Draft {
            model: Model::default(),
            selected: 0,
        };
        for _ in 1..LIMIT {
            draft.selected = 0;
            draft.append(None);
            let placed = draft.part();
            assert!(placed.validate().is_ok());
            assert!(
                draft.model.parts[..draft.selected]
                    .iter()
                    .all(|p| p.position != placed.position)
            );
        }
        assert_eq!(draft.model.parts[1].position, Vec3::X);
        assert_eq!(draft.model.parts[2].position, Vec3::NEG_X);
    }
}

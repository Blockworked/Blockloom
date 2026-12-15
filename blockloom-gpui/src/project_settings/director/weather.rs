//! Named weather drives the runtime's weather blend blocks.
use super::{
    DIALS, Director, Input, Panel, combo, control, draft, field, frame, number, row, text,
};
use blockloom_core::director::WeatherPreset;
use blockstitch_gpui::controls::{ControlEvent, Kit};
use blockstitch_view::controls::Control;
use gpui::{prelude::*, *};
use serde_json::json;
use std::rc::Rc;

pub(super) struct Weather {
    selector: Input,
    pub name: Input,
    inputs: Vec<(&'static str, &'static str, Input)>,
    builtins: Vec<WeatherPreset>,
    selected: usize,
    error: String,
}

impl Weather {
    pub fn new(
        data: &Director,
        kit: &Rc<Kit>,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Panel>,
    ) -> Self {
        let builtins = WeatherPreset::builtins();
        let options = builtins
            .iter()
            .chain(data.presets.iter())
            .map(|p| p.name.clone())
            .collect();
        let selector = control(
            kit.clone(),
            combo(options, 0),
            "Weather preset",
            width,
            window,
            cx,
        );
        let name = control(
            kit.clone(),
            field("", "New preset name"),
            "New preset name",
            width.min(260.),
            window,
            cx,
        );
        let inputs = DIALS
            .iter()
            .filter(|d| !d.name.starts_with("moon_"))
            .map(|d| (d.name, d.label))
            .chain([
                ("cloud_density", "Cloud density"),
                ("snow", "Snow"),
                ("storm", "Storm"),
                ("sunlight", "Sunlight"),
                ("ambient", "Ambient"),
                ("sky_exposure", "Sky exposure EV"),
                ("bloom", "Bloom"),
                ("saturation", "Saturation"),
            ])
            .map(|(key, label)| {
                (
                    key,
                    label,
                    control(kit.clone(), field("", ""), label, 104., window, cx),
                )
            })
            .collect();
        cx.subscribe(&selector, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Selected(i) = event {
                match this.save_weather(cx) {
                    Ok(()) => this.choose_weather(*i, cx),
                    Err(e) => {
                        this.weather.error = e;
                        this.sync_weather(cx);
                        cx.notify();
                    }
                }
            }
        })
        .detach();
        cx.subscribe(&name, |this, _, event: &ControlEvent, cx| {
            if matches!(event, ControlEvent::Accepted) {
                this.copy_weather(cx);
            }
        })
        .detach();
        Self {
            selector,
            name,
            inputs,
            builtins,
            selected: 0,
            error: String::new(),
        }
    }

    fn custom(&self) -> Option<usize> {
        self.selected.checked_sub(self.builtins.len())
    }
}

impl Panel {
    fn sync_weather(&self, cx: &mut App) {
        self.weather.selector.update(cx, |input, cx| {
            if let Control::Combo(c) = &mut input.control {
                c.current_index = self.weather.selected;
                c.model = self
                    .weather
                    .builtins
                    .iter()
                    .chain(self.data.presets.iter())
                    .map(|p| p.name.clone())
                    .collect();
            }
            cx.notify();
        });
    }

    pub(super) fn save_weather(&mut self, cx: &App) -> Result<(), String> {
        if let Some(i) = self.weather.custom() {
            let preset = &mut self.data.presets[i];
            let mut values = json!(preset.values);
            for (key, label, input) in &self.weather.inputs {
                values[*key] = json!(number(input, label, cx)?);
            }
            let mut next = preset.clone();
            next.values = serde_json::from_value(values).map_err(|e| e.to_string())?;
            let before = next.values;
            next.normalize();
            if before != next.values {
                let normalized = json!(next.values);
                let raw = json!(before);
                if let Some((key, label, _)) = self
                    .weather
                    .inputs
                    .iter()
                    .find(|(key, _, _)| raw[*key] != normalized[*key])
                {
                    return Err(format!(
                        "{label} is out of range. Try {}.",
                        normalized[*key]
                    ));
                }
            }
            *preset = next;
        }
        Ok(())
    }

    fn choose_weather(&mut self, i: usize, cx: &mut Context<Self>) {
        let weather = &mut self.weather;
        if i >= weather.builtins.len() + self.data.presets.len() {
            return;
        }
        weather.selected = i;
        weather.error.clear();
        if let Some(index) = weather.custom() {
            let values = json!(self.data.presets[index].values);
            for (key, _, input) in &weather.inputs {
                let value = values[*key].as_f64().unwrap_or_default() as f32;
                input.update(cx, |input, cx| input.set_text(&value.to_string(), cx));
            }
        }
        self.sync_weather(cx);
        cx.notify();
    }

    fn copy_weather(&mut self, cx: &mut Context<Self>) {
        let name = text(&self.weather.name, cx);
        let result = self.save_weather(cx).and_then(|()| {
            let w = &self.weather;
            let source = if let Some(i) = w.custom() {
                &self.data.presets[i]
            } else {
                &w.builtins[w.selected]
            };
            let copy = source.clone();
            draft::copy_preset(&mut self.data, copy, &name)
        });
        match result {
            Ok(()) => {
                self.weather
                    .name
                    .update(cx, |input, cx| input.set_text("", cx));
                self.choose_weather(
                    self.weather.builtins.len() + self.data.presets.len() - 1,
                    cx,
                );
            }
            Err(e) => {
                self.weather.error = e;
                cx.notify();
            }
        }
    }

    pub(super) fn weather_view(&self, mut body: Div, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let w = &self.weather;
        body = body.child(w.selector.clone()).child(
            row().child(w.name.clone()).child(
                frame::button(kit, "Save copy", false)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_weather(cx))),
            ),
        );
        if !w.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(w.error.clone()));
        }
        if let Some(i) = w.custom() {
            body = body.child(
                row().child(
                    frame::button(kit, "Delete preset", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this.weather.custom() == Some(i) {
                                this.data.presets.remove(i);
                                this.choose_weather(0, cx);
                            }
                        },
                    )),
                ),
            );
            for (_, label, input) in &w.inputs {
                body = body.child(
                    row()
                        .child(div().flex_1().child(*label))
                        .child(input.clone()),
                );
            }
        } else {
            body = body.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child("Save a copy of this built-in preset to edit its values."),
            );
        }
        body
    }
}

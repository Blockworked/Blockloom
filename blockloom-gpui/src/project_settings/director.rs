//! Edit the clock, curves and weather in one undoable Director draft.
mod curve;
pub(super) mod draft;
#[cfg(test)]
mod tests;
mod weather;

use super::{Input, control, field};
use crate::{backend::Command, frame};
use blockloom_core::director::{Director, TimeKey, TimeTrack};
use blockstitch_gpui::controls::{ControlEvent, Kit};
use blockstitch_view::controls::{Combo, Control, Switch};
use draft::DIALS;
pub(super) use draft::read;
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{cell::Cell, rc::Rc};

pub(super) struct Panel {
    kit: Rc<Kit>,
    initial: Director,
    data: Director,
    enabled: Input,
    clock: Input,
    length: Input,
    repeat: Input,
    track_selector: Input,
    track_loop: Input,
    dial: usize,
    selected: Option<usize>,
    key: [Input; 4],
    plot: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    error: String,
    weather: weather::Weather,
    pub presets: bool,
}

fn row() -> Div {
    div().flex().items_center().flex_wrap().flex_none().gap_2()
}

fn text(input: &Input, cx: &App) -> String {
    input.read(cx).text().unwrap_or_default()
}

fn number(input: &Input, label: &str, cx: &App) -> Result<f32, String> {
    text(input, cx)
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("Enter a number for {label}."))
}

fn toggle(name: &str, checked: bool) -> Control {
    Control::Switch(Switch {
        name: name.into(),
        checked,
        enabled: true,
        ..Default::default()
    })
}

fn combo(model: Vec<String>, current_index: usize) -> Control {
    Control::Combo(Combo {
        model,
        current_index,
        enabled: true,
        ..Default::default()
    })
}

fn set_checked(input: &Input, checked: bool, cx: &mut App) {
    input.update(cx, |input, cx| {
        if let Control::Switch(s) = &mut input.control {
            s.checked = checked
        }
        cx.notify();
    });
}

const KEY_LABELS: [&str; 4] = ["Hour", "Value", "In tangent", "Out tangent"];

impl Panel {
    pub fn new(
        kit: Rc<Kit>,
        data: Director,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut make = |spec, label, w| control(kit.clone(), spec, label, w, window, cx);
        let enabled = make(toggle("Director", data.enabled), "Director", 46.);
        let repeat = make(toggle("Loop day", data.loop_enabled), "Loop day", 46.);
        let clock = make(field(&data.time_of_day.to_string(), ""), "Start hour", 84.);
        let length = make(
            field(&data.day_length.to_string(), ""),
            "Seconds per day",
            84.,
        );
        let track_selector = make(
            combo(DIALS.iter().map(|d| d.label.to_string()).collect(), 0),
            "Track",
            width.min(224.),
        );
        let track_loop = make(
            toggle("Loop past midnight", false),
            "Loop past midnight",
            46.,
        );
        let key = KEY_LABELS.map(|label| make(field("", ""), label, 90.));
        cx.subscribe(&enabled, |this, _, e: &ControlEvent, cx| {
            if let ControlEvent::Toggled(on) = e {
                this.data.enabled = *on;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&repeat, |this, _, e: &ControlEvent, _| {
            if let ControlEvent::Toggled(on) = e {
                this.data.loop_enabled = *on;
            }
        })
        .detach();
        cx.subscribe(&track_loop, |this, _, e: &ControlEvent, cx| {
            if let ControlEvent::Toggled(on) = e {
                this.track().loop_enabled = *on;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&track_selector, |this, input, e: &ControlEvent, cx| {
            if let ControlEvent::Selected(i) = e
                && *i < DIALS.len()
            {
                if this.commit_key(cx) {
                    this.dial = *i;
                    this.reset_track(cx);
                } else {
                    input.update(cx, |input, cx| {
                        if let Control::Combo(c) = &mut input.control {
                            c.current_index = this.dial;
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        for input in &key {
            cx.subscribe(input, |this, _, e: &ControlEvent, cx| {
                if matches!(e, ControlEvent::Accepted | ControlEvent::EditingFinished) {
                    this.commit_key(cx);
                }
            })
            .detach();
        }
        let weather = weather::Weather::new(&data, &kit, width, window, cx);
        let mut panel = Self {
            kit,
            initial: data.clone(),
            data,
            enabled,
            clock,
            length,
            repeat,
            track_selector,
            track_loop,
            dial: 0,
            selected: None,
            key,
            plot: Default::default(),
            dragging: false,
            error: String::new(),
            weather,
            presets: false,
        };
        panel.reset_track(cx);
        panel
    }

    fn track(&mut self) -> &mut TimeTrack {
        (DIALS[self.dial].track)(&mut self.data)
    }

    fn reset_track(&mut self, cx: &mut Context<Self>) {
        let time = self.data.time_of_day;
        let track = self.track();
        let selection = track
            .keys
            .iter()
            .position(|k| k.time == time)
            .or_else(|| (!track.is_empty()).then_some(0));
        let repeat = track.loop_enabled;
        set_checked(&self.track_loop, repeat, cx);
        self.select_key(selection, cx);
    }

    fn select_key(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        self.selected = i;
        self.error.clear();
        if let Some(i) = i {
            let k = self.track().keys[i];
            for (input, value) in
                self.key
                    .iter()
                    .zip([k.time, k.value, k.in_tangent, k.out_tangent])
            {
                input.update(cx, |f, cx| f.set_text(&value.to_string(), cx));
            }
        }
        cx.notify();
    }

    fn edit_key(&mut self, cx: &App) -> Result<(), String> {
        if let Some(i) = self.selected {
            let [a, b, c, d] = &self.key;
            let key = TimeKey {
                time: number(a, "hour", cx)?,
                value: number(b, "value", cx)?,
                in_tangent: number(c, "in tangent", cx)?,
                out_tangent: number(d, "out tangent", cx)?,
            };
            if key.in_tangent.abs() > 1e6 || key.out_tangent.abs() > 1e6 {
                return Err("Keep tangents between -1000000 and 1000000.".into());
            }
            self.selected = Some(draft::write(self.track(), Some(i), key)?);
        }
        Ok(())
    }

    fn commit_key(&mut self, cx: &mut Context<Self>) -> bool {
        self.error = self.edit_key(cx).err().unwrap_or_default();
        cx.notify();
        self.error.is_empty()
    }

    fn add_at_clock(&mut self, cx: &mut Context<Self>) {
        if !self.commit_key(cx) {
            return;
        }
        let result = number(&self.clock, "start hour", cx).and_then(|hour| {
            let track = self.track();
            let key = TimeKey::at(hour, track.sample(hour).unwrap_or(0.));
            draft::write(track, None, key)
        });
        match result {
            Ok(i) => self.select_key(Some(i), cx),
            Err(e) => {
                self.error = e;
                cx.notify();
            }
        }
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.commit_key(cx) {
            return;
        }
        let count = self.track().keys.len();
        if count > 0 {
            let i = match self.selected {
                Some(i) if forward => (i + 1) % count,
                Some(i) => (i + count - 1) % count,
                None if forward => 0,
                None => count - 1,
            };
            self.select_key(Some(i), cx);
        }
    }

    fn stamp(&mut self, moment: &str, cx: &mut Context<Self>) {
        if !self.commit_key(cx) {
            return;
        }
        if let Err(e) = draft::stamp(&mut self.data, moment) {
            self.error = e;
            cx.notify();
            return;
        }
        set_checked(&self.enabled, true, cx);
        self.clock.update(cx, |f, cx| {
            f.set_text(&self.data.time_of_day.to_string(), cx)
        });
        self.reset_track(cx);
    }

    pub fn commands(
        &mut self,
        project: &Value,
        weather: bool,
        cx: &App,
    ) -> Result<Vec<Command>, String> {
        if !weather {
            self.edit_key(cx)?;
            let hour = number(&self.clock, "start hour", cx)?;
            let length = number(&self.length, "seconds per day", cx)?;
            if !(0.0..24.).contains(&hour) || !(0.0..=86400.).contains(&length) {
                return Err(
                    "Use a start hour below 24 and a day length of 0 to 86400 seconds.".into(),
                );
            }
            self.data.time_of_day = hour;
            self.data.day_length = length;
            return Ok(vec![]);
        }
        self.save_weather(cx)?;
        if !text(&self.weather.name, cx).trim().is_empty() {
            return Err("Save the weather copy or clear its name first.".into());
        }
        draft::changes(&self.initial, &self.data, project)
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap_2().flex_none().w_full();
        if self.presets {
            return self.weather_view(body, cx);
        }
        let kit = &self.kit;
        let dim = kit.c("textDim");
        body = body
            .child(
                row()
                    .child("Director")
                    .child(self.enabled.clone())
                    .child("Loop day")
                    .child(self.repeat.clone()),
            )
            .child(
                row()
                    .child("Start hour")
                    .child(self.clock.clone())
                    .child("Seconds per day")
                    .child(self.length.clone()),
            );
        let mut moments = row().child("Insert");
        for label in ["Dawn", "Noon", "Dusk", "Midnight"] {
            moments = moments.child(
                frame::button(kit, label, false)
                    .px_2()
                    .h(px(28.))
                    .on_click(cx.listener(move |this, _, _, cx| this.stamp(label, cx))),
            );
        }
        body = body
            .child(moments)
            .child(
                row()
                    .child(self.track_selector.clone())
                    .child("Loop past midnight")
                    .child(self.track_loop.clone()),
            )
            .child(self.curve(cx))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(dim)
                    .child("Click to add a key. Drag to move it. Double-click to remove it."),
            );
        let count = self.track().keys.len();
        let mut keys = row().child(
            frame::button(&self.kit, "Add at start hour", false)
                .on_click(cx.listener(|this, _, _, cx| this.add_at_clock(cx))),
        );
        if count > 0 {
            for (label, next) in [("Previous key", false), ("Next key", true)] {
                keys = keys.child(
                    frame::button(&self.kit, label, false)
                        .on_click(cx.listener(move |this, _, _, cx| this.step(next, cx))),
                );
            }
        }
        if self.selected.is_some() {
            keys = keys.child(
                frame::button(&self.kit, "Remove key", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(i) = this.selected {
                            this.remove_key(i, cx);
                        }
                    },
                )),
            );
        }
        if self.selected.is_some() {
            let mut fields = row();
            for (input, label) in self.key.iter().zip(KEY_LABELS) {
                fields = fields.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_size(px(12.)).text_color(dim).child(label))
                        .child(input.clone()),
                );
            }
            body = body.child(fields);
        }
        body = body.child(keys);
        if !self.error.is_empty() {
            body = body.child(
                div()
                    .text_color(self.kit.c("danger"))
                    .child(self.error.clone()),
            );
        }
        body
    }
}

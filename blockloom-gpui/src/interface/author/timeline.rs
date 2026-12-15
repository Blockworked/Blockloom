//! Keys are sampled locally. Each completed edit replaces one animation.
use super::*;
use blockloom_core::ui::{
    ANIMATABLE_COLORS, ANIMATABLE_NUMBERS, UiAction, UiAnimation, UiDo, UiEase, UiEventKind, UiKey,
    UiKeyValue, UiLength, UiProp, UiPropertyEdit, UiTrack,
};
use std::{cell::Cell, rc::Rc};

const NAME: &str = "Animation name";
const PICK: &str = "Animation";
const PROPERTY: &str = "Property";
const EASE: &str = "Easing";
const TIME: &str = "Seconds";
const VALUE: &str = "Key value";
const DURATION: &str = "Duration";
const EASES: [UiEase; 4] = [
    UiEase::Linear,
    UiEase::EaseIn,
    UiEase::EaseOut,
    UiEase::EaseInOut,
];
fn properties() -> impl Iterator<Item = UiProp> {
    ANIMATABLE_NUMBERS.into_iter().chain(ANIMATABLE_COLORS)
}

struct Gesture {
    key: Option<(usize, usize)>,
    start: Pixels,
    lane: Bounds<Pixels>,
}

#[derive(Default)]
pub(super) struct Timeline {
    name: String,
    selected: Option<(usize, usize)>,
    property: usize,
    ease: usize,
    time: f32,
    preview: bool,
    drag: Option<Gesture>,
}

impl Timeline {
    pub(super) fn stop(&mut self) {
        self.preview = false;
        self.drag = None;
    }

    pub(super) fn sync(&mut self, doc: &UiDocument, inputs: &HashMap<&str, Input>, cx: &mut App) {
        self.stop();
        self.selected = None;
        if !doc.animations.contains_key(&self.name) {
            self.name = doc.animations.keys().next().cloned().unwrap_or_default();
            self.time = 0.;
        }
        if let Some(animation) = doc.animations.get(&self.name) {
            self.time = self.time.min(animation.duration);
            fill(inputs, DURATION, &animation.duration.to_string(), cx);
        }
        fill(inputs, TIME, &self.time.to_string(), cx);
        fill(inputs, VALUE, "", cx);
    }
}

fn action_for(name: &str, widget: &UiWidget) -> UiEdit {
    let mut actions = widget.actions.clone();
    let play = UiAction {
        on: UiEventKind::Click,
        run: UiDo::PlayAnimation { name: name.into() },
    };
    if actions.contains(&play) {
        actions.retain(|a| *a != play);
    } else {
        actions.push(play);
    }
    UiEdit::SetProperty {
        id: widget.element.id.clone(),
        property: UiPropertyEdit::Actions(actions),
    }
}

fn value_text(value: &UiKeyValue) -> String {
    match value {
        UiKeyValue::Number(n) => n.to_string(),
        UiKeyValue::Color(c) => c.clone(),
    }
}

fn default_value(widget: &UiWidget, prop: UiProp) -> Option<String> {
    let e = &widget.element;
    let style = &widget.style.normal;
    Some(
        match prop {
            UiProp::Background => return style.background.clone(),
            UiProp::TextColor => return style.text_color.clone(),
            UiProp::Width => e.size[0],
            UiProp::Height => e.size[1],
            UiProp::TextSize => style.text_size.unwrap_or(16.),
            UiProp::CornerRadius => style.radius.unwrap_or(5.),
            UiProp::Padding => widget.layout.as_ref().map_or(0., |l| l.padding[0]),
            UiProp::Opacity => widget.fx.opacity,
            UiProp::OffsetX => widget.fx.offset[0],
            UiProp::OffsetY => widget.fx.offset[1],
            UiProp::Rotation => widget.fx.rotation,
            UiProp::Value => return Some(e.value.as_text()),
            _ => return None,
        }
        .to_string(),
    )
}

fn number(raw: &str) -> Result<f32, String> {
    raw.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or("Enter a finite number.".into())
}

fn write_key(
    animation: &mut UiAnimation,
    widget: &str,
    property: UiProp,
    key: UiKey,
    replace: Option<(usize, usize)>,
) -> Result<(), String> {
    if !(0. ..=3600.).contains(&key.time) {
        return Err("Enter a time between 0 and 3600 seconds.".into());
    }
    if let Some((track, index)) = replace {
        let lane = animation
            .tracks
            .get_mut(track)
            .filter(|t| t.widget == widget && t.property == property && index < t.keys.len())
            .ok_or("Select the key again.")?;
        lane.keys.remove(index);
    }
    animation.duration = animation.duration.max(key.time);
    let index = animation
        .tracks
        .iter()
        .position(|t| t.widget == widget && t.property == property)
        .unwrap_or_else(|| {
            animation.tracks.push(UiTrack {
                widget: widget.into(),
                property,
                keys: Vec::new(),
            });
            animation.tracks.len() - 1
        });
    let keys = &mut animation.tracks[index].keys;
    keys.retain(|k| k.time != key.time);
    keys.push(key);
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    animation.validate()
}

fn change_length(animation: &mut UiAnimation, seconds: f32) -> Result<(), String> {
    if !(seconds > 0. && seconds <= 3600.) {
        return Err("Enter a duration above zero and up to 3600 seconds.".into());
    }
    if animation
        .tracks
        .iter()
        .any(|t| t.keys.iter().any(|k| k.time > seconds))
    {
        return Err("Move or remove later keys before shortening the animation.".into());
    }
    animation.duration = seconds;
    Ok(())
}

impl Designer {
    pub(super) fn pick_timeline(
        &mut self,
        label: &str,
        index: usize,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let Author {
            timeline: t,
            inputs,
            ..
        } = &mut self.author;
        match label {
            PICK => {
                t.name = name;
                t.time = 0.;
                t.sync(&self.document, inputs, cx);
            }
            PROPERTY => {
                t.property = index;
                t.selected = None;
                fill(inputs, VALUE, "", cx);
            }
            EASE => t.ease = index,
            _ => return,
        }
        cx.notify();
    }

    fn animation(&self) -> Option<&UiAnimation> {
        self.document.animations.get(&self.author.timeline.name)
    }

    fn change_animation(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut UiAnimation) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut animation = self
            .animation()
            .ok_or("Choose an animation first.")?
            .clone();
        change(&mut animation)?;
        self.submit(
            UiEdit::SetAnimation {
                name: self.author.timeline.name.clone(),
                animation: Some(animation),
            },
            cx,
        );
        Ok(())
    }

    fn save_key(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let t = &self.author.timeline;
        let Some(widget) = self.selected().filter(|w| w.world_actor.is_empty()) else {
            return Err("Select a screen widget first.".into());
        };
        let property = properties().nth(t.property).ok_or("Choose a property.")?;
        let mut raw = self.author.text(VALUE, cx);
        if raw.is_empty() {
            raw = default_value(widget, property).ok_or("Enter a key value.")?;
        }
        let value = if ANIMATABLE_COLORS.contains(&property) {
            UiKeyValue::Color(raw)
        } else {
            UiKeyValue::Number(number(&raw)? as f64)
        };
        let time = number(&self.author.text(TIME, cx))?;
        let key = UiKey {
            time,
            value,
            ease: EASES[t.ease],
        };
        let selected = t.selected;
        let id = self.selected.clone();
        self.change_animation(cx, |a| write_key(a, &id, property, key, selected))?;
        self.author.timeline.time = time;
        Ok(())
    }

    pub(super) fn timeline_controls(
        &mut self,
        mut panel: Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if let Some((i, _)) = self.author.timeline.selected
            && self
                .animation()
                .and_then(|a| a.tracks.get(i))
                .is_none_or(|track| track.widget != self.selected)
        {
            self.author.timeline.selected = None;
            self.author.timeline.stop();
            fill(&self.author.inputs, VALUE, "", cx);
        }
        let name = self.entry(NAME, 146., "", window, cx);
        panel = panel
            .child(title("Animation"))
            .child(
                row()
                    .child(name)
                    .child(self.tool_button("New", cx, |this, cx| {
                        let name = this.author.text(NAME, cx);
                        if name.is_empty() || this.document.animations.contains_key(&name) {
                            return Err("Enter an unused animation name.".into());
                        }
                        this.author.timeline.name = name.clone();
                        this.author.timeline.time = 0.;
                        this.submit(
                            UiEdit::SetAnimation {
                                name,
                                animation: Some(UiAnimation {
                                    duration: 1.,
                                    looping: false,
                                    tracks: vec![],
                                }),
                            },
                            cx,
                        );
                        fill(&this.author.inputs, NAME, "", cx);
                        Ok(())
                    })),
            );
        let Some(a) = self.animation() else {
            return panel.child(
                self.hint("Create an animation, then select a widget to add its first key."),
            );
        };
        let duration = a.duration;
        let looping = a.looping;
        let names: Vec<_> = self.document.animations.keys().cloned().collect();
        let index = names
            .iter()
            .position(|s| s == &self.author.timeline.name)
            .unwrap();
        panel = panel.child(self.choose(PICK, names, index, window, cx));
        let seconds = self.entry(DURATION, 76., &duration.to_string(), window, cx);
        panel = panel.child(row().child(seconds).child("s").child(self.tool_button(
            "Set length",
            cx,
            |this, cx| {
                let seconds = number(&this.author.text(DURATION, cx))?;
                this.change_animation(cx, |a| change_length(a, seconds))
            },
        )));
        panel = panel.child(
            row()
                .child(
                    self.tool_button(
                        if looping { "Loop on" } else { "Loop off" },
                        cx,
                        |this, cx| {
                            this.change_animation(cx, |a| {
                                a.looping = !a.looping;
                                Ok(())
                            })
                        },
                    )
                    .when(looping, |s| s.bg(self.kit.c("selection"))),
                )
                .child(
                    self.tool_button("Delete", cx, |this, cx| {
                        this.submit(
                            UiEdit::SetAnimation {
                                name: this.author.timeline.name.clone(),
                                animation: None,
                            },
                            cx,
                        );
                        Ok(())
                    })
                    .text_color(self.kit.c("danger")),
                ),
        );
        let t = &self.author.timeline;
        let selected = t.selected;
        let property = t.property;
        let ease = t.ease;
        let time = t.time.to_string();
        let key_was_selected = selected.is_some();
        let Some(widget) = self.selected().filter(|w| w.world_actor.is_empty()) else {
            return panel.child(self.hint("Select a widget or a key in the timeline."));
        };
        let play = widget.actions.iter().any(|a| {
            a.on == UiEventKind::Click
                && matches!(&a.run,UiDo::PlayAnimation{name} if name==&t.name)
        });
        let current = default_value(widget, properties().nth(property).unwrap())
            .unwrap_or_else(|| "#RRGGBBAA".to_owned());
        panel = panel
            .child(
                title(if key_was_selected {
                    "Selected key"
                } else {
                    "New key"
                })
                .mt_2(),
            )
            .child(self.hint(self.selected.clone()))
            .child(self.choose(
                PROPERTY,
                properties().map(|p| p.name().to_owned()).collect(),
                property,
                window,
                cx,
            ))
            .child(self.hint(format!("Value defaults to {current}")))
            .child(
                row()
                    .child(self.entry(TIME, 74., &time, window, cx))
                    .child("s")
                    .child(self.entry(VALUE, 116., "", window, cx)),
            )
            .child(self.choose(
                EASE,
                EASES.map(|ease| format!("{ease:?}")).to_vec(),
                ease,
                window,
                cx,
            ))
            .child(row().child(self.tool_button(
                if key_was_selected {
                    "Update key"
                } else {
                    "Add key"
                },
                cx,
                Self::save_key,
            )));
        if let Some((track, key)) = selected {
            panel = panel.child(
                row()
                    .child(self.tool_button("New key", cx, |this, cx| {
                        this.author.timeline.selected = None;
                        fill(&this.author.inputs, VALUE, "", cx);
                        Ok(())
                    }))
                    .child(
                        self.tool_button("Remove key", cx, move |this, cx| {
                            this.change_animation(cx, |a| {
                                a.tracks[track].keys.remove(key);
                                if a.tracks[track].keys.is_empty() {
                                    a.tracks.remove(track);
                                }
                                Ok(())
                            })
                        })
                        .text_color(self.kit.c("danger")),
                    ),
            );
        }
        panel
            .child(title("Widget action").mt_2())
            .child(self.tool_button(
                if play {
                    "Remove play on click"
                } else {
                    "Play on click"
                },
                cx,
                |this, cx| {
                    let widget = this.selected().ok_or("Select a widget.")?;
                    this.submit(action_for(&this.author.timeline.name, widget), cx);
                    Ok(())
                },
            ))
    }
}

fn apply_sample(w: &mut UiWidget, property: UiProp, sample: UiKeyValue) {
    let paint = &mut w.style.normal;
    if let UiKeyValue::Color(color) = sample {
        match property {
            UiProp::TextColor => paint.text_color = Some(color),
            UiProp::Background => paint.background = Some(color),
            _ => {}
        }
    } else if let UiKeyValue::Number(value) = sample {
        let n = value as f32;
        if !n.is_finite() {
            return;
        }
        match property {
            UiProp::Width | UiProp::Height => {
                let axis = usize::from(property == UiProp::Height);
                w.element.size[axis] = n.max(0.);
                if let Some(layout) = &mut w.layout {
                    if axis == 0 {
                        layout.width = UiLength::Px(n.max(0.));
                    } else {
                        layout.height = UiLength::Px(n.max(0.));
                    }
                }
            }
            UiProp::Value => w.element.content = format!("{n:.2}"),
            UiProp::CornerRadius => paint.radius = Some(n.max(0.)),
            UiProp::TextSize => paint.text_size = Some(n.max(1.)),
            UiProp::Padding => w.layout.get_or_insert_default().padding = [n.max(0.); 4],
            UiProp::Opacity => w.fx.opacity = n.clamp(0., 1.),
            UiProp::OffsetX => w.fx.offset[0] = n,
            UiProp::OffsetY => w.fx.offset[1] = n,
            UiProp::Rotation => w.fx.rotation = n,
            _ => {}
        }
    }
}

fn time_at(x: Pixels, lane: Bounds<Pixels>, duration: f32) -> f32 {
    let unit = f32::from(x - lane.left() - px(5.)) / (f32::from(lane.size.width) - 10.).max(1.);
    ((unit * duration * 100.).round() / 100.).clamp(0., duration)
}

impl Designer {
    pub(in crate::interface) fn timeline_samples(&self) -> HashMap<usize, UiWidget> {
        let mut samples = HashMap::new();
        let t = &self.author.timeline;
        if self.author.panel == Panel::Timeline
            && t.preview
            && let Some(a) = self.animation()
        {
            for track in &a.tracks {
                if let Some(&index) = self.tree.indices.get(&track.widget)
                    && let Some(value) = track.sample(t.time)
                {
                    let w = samples
                        .entry(index)
                        .or_insert_with(|| self.document.widgets[index].clone());
                    apply_sample(w, track.property, value);
                }
            }
        }
        samples
    }

    fn begin_scrub(
        &mut self,
        track: Option<usize>,
        x: Pixels,
        lane: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(a) = self.animation() else { return };
        let width = (f32::from(lane.size.width) - 10.).max(1.);
        let at = f32::from(x - lane.left() - px(5.));
        let key = track.and_then(|i| {
            a.tracks[i]
                .keys
                .iter()
                .enumerate()
                .map(|(k, key)| (k, (key.time / a.duration * width - at).abs()))
                .filter(|(_, distance)| *distance <= 8.)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| (i, k))
        });
        let mut time = time_at(x, lane, a.duration);
        let point = key.map(|(i, k)| {
            let track = &a.tracks[i];
            let key = &track.keys[k];
            time = key.time;
            (track.widget.clone(), track.property, key.clone())
        });
        self.focus.focus(window, cx);
        self.drag = None;
        self.problem = None;
        let Author {
            timeline: t,
            inputs,
            ..
        } = &mut self.author;
        if let Some((id, property, key)) = point {
            self.selected = id;
            self.hierarchy.extra.clear();
            t.property = properties().position(|p| p == property).unwrap_or_default();
            t.ease = EASES
                .iter()
                .position(|e| *e == key.ease)
                .unwrap_or_default();
            fill(inputs, VALUE, &value_text(&key.value), cx);
        } else {
            fill(inputs, VALUE, "", cx);
        }
        fill(inputs, TIME, &time.to_string(), cx);
        t.selected = key;
        t.time = time;
        t.preview = true;
        t.drag = Some(Gesture {
            key,
            start: x,
            lane,
        });
        self.reveal();
        cx.notify();
    }

    fn scrub(&mut self, x: Pixels, finish: bool, cx: &mut Context<Self>) {
        let Some(drag) = &self.author.timeline.drag else {
            return;
        };
        let Some(a) = self.animation() else {
            return;
        };
        let moved = f32::from(x - drag.start).abs() > 2.;
        let (selected, time) = (drag.key, time_at(x, drag.lane, a.duration));
        if finish {
            self.author.timeline.drag = None;
        }
        if !moved && selected.is_some() {
            return;
        }
        self.author.timeline.time = time;
        fill(&self.author.inputs, TIME, &time.to_string(), cx);
        if finish
            && let Some((i, k)) = selected
            && let Err(e) = self.change_animation(cx, |a| {
                let t = &a.tracks[i];
                let (id, prop, mut key) = (t.widget.clone(), t.property, t.keys[k].clone());
                key.time = time;
                write_key(a, &id, prop, key, selected)
            })
        {
            self.problem = Some(e);
        }
        cx.notify();
    }

    fn lane(&self, track: Option<usize>, animation: &UiAnimation, cx: &Context<Self>) -> Div {
        let t = &self.author.timeline;
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let frame = bounds.clone();
        let accent = self.kit.c("accent");
        let mut lane = div()
            .id(("animation-lane", track.map_or(0, |i| i + 1)))
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .relative()
            .rounded(px(4.))
            .bg(self.kit.c("field"))
            .cursor_pointer()
            .child(
                canvas(|_, _, _| (), move |rect, _, _, _| frame.set(rect))
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.begin_scrub(track, event.position.x, bounds.get(), window, cx);
                }),
            );
        let mut line = div().absolute().left(px(5.)).right(px(5.)).h_full();
        let mut item = row().w_full();
        if let Some(i) = track {
            let lane = &animation.tracks[i];
            let name = format!("{} · {}", lane.widget, lane.property.name());
            item = item.child(div().w(px(122.)).flex_none().truncate().child(name));
            for (k, key) in lane.keys.iter().enumerate() {
                let selected = t.selected == Some((i, k));
                let at = if selected && t.drag.is_some() {
                    t.time
                } else {
                    key.time
                };
                line = line.child(
                    div()
                        .absolute()
                        .top(px(7.))
                        .left(relative(at / animation.duration))
                        .ml(px(-5.))
                        .size(px(10.))
                        .rounded(px(3.))
                        .bg(if selected {
                            self.kit.c("warning")
                        } else {
                            accent
                        }),
                );
            }
        } else {
            item = item.child(
                div()
                    .w(px(122.))
                    .flex_none()
                    .child(format!("{:.2} / {:.2} s", t.time, animation.duration)),
            );
            line = line
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_size(px(10.))
                .text_color(self.kit.c("textDim"));
            for i in 0..=4 {
                line = line.child(format!("{:.2}", animation.duration * i as f32 / 4.));
            }
        }
        if t.preview {
            line = line.child(
                div()
                    .absolute()
                    .top_0()
                    .left(relative(t.time / animation.duration))
                    .w(px(1.))
                    .h_full()
                    .bg(accent),
            );
        }
        lane = lane.child(line);
        item.child(lane)
    }

    pub(in crate::interface) fn timeline_lanes(&self, cx: &Context<Self>) -> Option<Div> {
        if self.author.panel != Panel::Timeline {
            return None;
        }
        let a = self.animation()?;
        let preview = self.author.timeline.preview;
        let mut lanes = div()
            .id("ui-animation-tracks")
            .max_h(px(122.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for i in 0..a.tracks.len() {
            lanes = lanes.child(self.lane(Some(i), a, cx));
        }
        let mut bar = row()
            .child(self.tool_button(
                if preview { "Stop preview" } else { "Preview" },
                cx,
                |this, _| {
                    let t = &mut this.author.timeline;
                    t.preview = !t.preview;
                    t.drag = None;
                    Ok(())
                },
            ))
            .child(self.hint("Drag the ruler to preview. Drag a key to move it."));
        if preview
            && a.tracks
                .iter()
                .any(|track| track.property == UiProp::Rotation)
        {
            bar = bar.child(self.hint("Check rotation in Game."));
        }
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .border_t_1()
                .border_color(self.kit.c("borderSoft"))
                .pt_1()
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    if e.dragging() {
                        this.scrub(e.position.x, false, cx);
                    } else if this.author.timeline.drag.take().is_some() {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseUpEvent, _, cx| this.scrub(e.position.x, true, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseUpEvent, _, cx| this.scrub(e.position.x, true, cx)),
                )
                .child(bar)
                .child(self.lane(None, a, cx))
                .child(lanes),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        UiAnimation, UiEase, UiKey, UiKeyValue, UiProp, UiWidget, apply_sample, change_length,
        number, time_at, write_key,
    };
    use gpui::{Bounds, point, px, size};
    fn empty() -> UiAnimation {
        UiAnimation {
            duration: 1.,
            looping: false,
            tracks: vec![],
        }
    }
    fn key(time: f32, value: f64) -> UiKey {
        UiKey {
            time,
            value: UiKeyValue::Number(value),
            ease: UiEase::EaseIn,
        }
    }
    #[test]
    fn retiming_sorts_keys_replaces_collisions_and_extends_the_animation() {
        let mut a = empty();
        write_key(&mut a, "title", UiProp::Opacity, key(2., 1.), None).unwrap();
        write_key(&mut a, "title", UiProp::Opacity, key(0., 0.), None).unwrap();
        assert_eq!(a.duration, 2.);
        assert_eq!(a.tracks[0].sample(1.), Some(UiKeyValue::Number(0.25)));
        assert!(change_length(&mut a, 1.).is_err());
        assert_eq!(a.duration, 2.);
        write_key(&mut a, "title", UiProp::Opacity, key(2., 0.7), Some((0, 0))).unwrap();
        assert_eq!(a.tracks[0].keys, vec![key(2., 0.7)]);
        assert!(write_key(&mut a, "title", UiProp::Width, key(-1., 1.), None).is_err());
        assert!(write_key(&mut a, "title", UiProp::Background, key(0., 1.), None).is_err());
        assert!(number("NaN").is_err());
    }
    #[test]
    fn ruler_uses_local_bounds_and_sampling_never_changes_the_saved_widget() {
        let lane = Bounds::new(point(px(320.), px(75.)), size(px(210.), px(24.)));
        assert_eq!(time_at(px(310.), lane, 2.), 0.);
        assert_eq!(time_at(px(425.), lane, 2.), 1.);
        assert_eq!(time_at(px(530.), lane, 2.), 2.);
        let w = UiWidget::default();
        let mut shown = w.clone();
        apply_sample(&mut shown, UiProp::Opacity, UiKeyValue::Number(0.22));
        apply_sample(&mut shown, UiProp::OffsetX, UiKeyValue::Number(48.));
        apply_sample(
            &mut shown,
            UiProp::Background,
            UiKeyValue::Color("#123456".into()),
        );
        assert_eq!(shown.fx.offset, [48., 0.]);
        assert_eq!(shown.fx.opacity, 0.22);
        assert_eq!(shown.style.normal.background.as_deref(), Some("#123456"));
        assert_eq!(w, UiWidget::default());
    }
}

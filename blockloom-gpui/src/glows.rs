//! The Glows panel: what glows on a luminous body, drawn on it in the scene
//! view, with its light, its time and the mark it leaves; a slider over the
//! clock, and the places to look from. Every change goes to the project at
//! once, in one undo step. Only the time and the view are the panel's own.
mod form;
mod pages;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::luminous::{GlowEvent, LuminousBody};
use blockloom_protocol::{GlowBrush, GlowView};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field as TextField, Slider};
use form::{Field, Kind};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// Narrower than this, what is picked goes under the list.
const WIDE: f64 = 620.;

/// What the panel wants of the editor.
pub(super) enum Ask {
    /// A command for the project.
    Do(&'static str, Value),
    /// The time shown and the brush, and whether the brush is out.
    View(GlowView, bool),
}

/// An actor the panel knows of.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    id: String,
    name: String,
    /// A sphere, which can be a luminous body.
    round: bool,
    site: bool,
}

struct Input {
    control: Entity<StitchControl>,
    value: String,
}

pub(super) struct GlowsPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    actors: Vec<Place>,
    /// The bodies there are, by actor, and the one that is open.
    bodies: Vec<(String, LuminousBody)>,
    open: Option<String>,
    /// The event worked on, by id.
    pick: String,
    selected: String,
    running: bool,
    /// What the scene view is told: the time, the brush and the event.
    view: GlowView,
    brushing: bool,
    inputs: HashMap<String, Input>,
    refused: Option<String>,
    /// Where the curve was last drawn, the point held on it and how it looks
    /// meanwhile.
    chart: Rc<Cell<Bounds<Pixels>>>,
    held: Option<(usize, GlowEvent)>,
}

impl EventEmitter<Ask> for GlowsPanel {}

impl Editor {
    pub(crate) fn ensure_glows(&mut self, cx: &mut Context<Self>) -> Entity<GlowsPanel> {
        if let Some(panel) = &self.glows {
            return panel.clone();
        }
        let panel = cx.new(|cx| GlowsPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.glows.as_ref() != Some(&source) {
                return;
            }
            match ask {
                Ask::Do(cmd, args) => this.request(cmd, args.clone(), cx),
                Ask::View(view, on) => this.show_glow_view(view.clone(), *on, cx),
            }
        })
        .detach();
        self.glows = Some(panel.clone());
        self.sync_glows(cx);
        panel
    }

    /// Opens what glows on `actor`, wherever the panel is.
    pub(super) fn open_glows(
        &mut self,
        actor: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_glows(cx);
        self.reveal_dock_panel(PanelId::Glows, window, cx);
        panel.update(cx, |panel, cx| {
            panel.finish_fields(cx);
            panel.show(Some(actor), cx);
        });
        self.sync_glows(cx);
    }

    pub(super) fn sync_glows(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.glows {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// The time it looks at is only the scene view's while the panel is open.
    pub(super) fn show_glows(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Glows);
        if let Some(panel) = &self.glows
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.brushing &= shown;
                panel.tell(cx);
            });
        }
    }

    /// Another scene tool was picked up, so the brush is put down.
    pub(super) fn drop_glow_brush(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.glows {
            panel.update(cx, |panel, cx| {
                if std::mem::take(&mut panel.brushing) {
                    cx.notify();
                }
            });
        }
    }
}

impl GlowsPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            actors: vec![],
            bodies: vec![],
            open: None,
            pick: String::new(),
            selected: String::new(),
            running: false,
            view: GlowView::default(),
            brushing: false,
            inputs: HashMap::new(),
            refused: None,
            chart: Rc::default(),
            held: None,
        }
    }

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let (actors, bodies) = read(&state["project"]);
        let before = self.body().map(|b| b.events.len()).unwrap_or_default();
        if self.actors != actors || self.bodies != bodies {
            (self.actors, self.bodies) = (actors, bodies);
            cx.notify();
        }
        let selected = state["selected_actor"].as_str().unwrap_or_default();
        // Picking a body in the scene opens it here.
        if self.selected != selected {
            self.selected = selected.to_string();
            let round = |a: &Place| a.id == selected && a.round;
            if self.actors.iter().any(round) && self.open.as_deref() != Some(selected) {
                self.show(Some(selected.to_string()), cx);
            }
            cx.notify();
        }
        let there = |id: &String| self.actors.iter().any(|a| a.id == *id && a.round);
        if !self.open.as_ref().is_some_and(there) {
            let first = self.bodies.first().map(|(id, _)| id.clone());
            if self.open != first {
                self.show(first, cx);
            }
        }
        self.settle(before, cx);
        let running = state["running"] == true;
        if self.running != running {
            self.running = running;
            cx.notify();
        }
    }

    /// Keeps hold of an event that is there, and picks a new one up.
    fn settle(&mut self, before: usize, cx: &mut Context<Self>) {
        let Some(body) = self.body() else {
            return;
        };
        let pick = match body.events.last() {
            None => String::new(),
            Some(last) if body.events.len() > before => last.id.clone(),
            _ if body.events.iter().any(|e| e.id == self.pick) => return self.tell(cx),
            _ => body.events[0].id.clone(),
        };
        if self.pick != pick {
            self.pick = pick;
            self.inputs.clear();
        }
        self.tell(cx);
    }

    fn body(&self) -> Option<&LuminousBody> {
        let open = self.open.as_ref()?;
        (self.bodies.iter().find(|(id, _)| id == open)).map(|(_, body)| body)
    }

    fn event(&self) -> Option<&GlowEvent> {
        self.body()?.events.iter().find(|e| e.id == self.pick)
    }

    fn show(&mut self, body: Option<String>, cx: &mut Context<Self>) {
        self.open = body;
        self.pick =
            (self.body().and_then(|b| b.events.first())).map_or_else(String::new, |e| e.id.clone());
        self.inputs.clear();
        (self.refused, self.held) = (None, None);
        self.tell(cx);
        cx.notify();
    }

    /// Tells the scene view the time and the brush, when they changed.
    fn tell(&mut self, cx: &mut Context<Self>) {
        self.view.event = self.pick.clone();
        let mut view = self.view.clone();
        if !self.shown {
            view.clock = None;
        }
        // The brush works on the selected actor.
        let on = self.brushing && self.open.as_deref() == Some(self.selected.as_str());
        cx.emit(Ask::View(view, on));
    }

    pub(super) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.width - width).abs() >= 1. {
            self.width = width;
            cx.notify();
        }
    }

    pub(super) fn set_kit(&mut self, kit: Rc<Kit>, cx: &mut Context<Self>) {
        self.kit = kit;
        self.inputs.clear();
        cx.notify();
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        (self.inputs.values()).any(|input| input.control.focus_handle(cx).is_focused(window))
    }

    // ── Asking ──────────────────────────────────────────────────────────

    /// Asks something about the open body.
    fn ask(&mut self, cmd: &'static str, mut args: Value, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            args["actorId"] = json!(open);
            self.refused = None;
            cx.emit(Ask::Do(cmd, args));
            cx.notify();
        }
    }

    fn change(&mut self, change: Value, cx: &mut Context<Self>) {
        let args = json!({"glow": self.pick, "change": change});
        self.ask("edit_glow", args, cx);
    }

    fn add(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.ask("add_glow", json!({ "kind": kind }), cx);
    }

    fn choose(&mut self, event: String, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.pick != event {
            self.pick = event;
            self.inputs.clear();
            self.tell(cx);
        }
        cx.notify();
    }

    /// Takes a brush up, or puts it down again.
    fn brush(&mut self, brush: GlowBrush, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.brushing = !(self.brushing && self.view.brush == brush);
        self.view.brush = brush;
        if let Some(open) = self.open.clone()
            && self.selected != open
        {
            self.selected = open.clone();
            cx.emit(Ask::Do("select_actor", json!({"actorId": open})));
        }
        self.tell(cx);
        cx.notify();
    }

    fn look(&mut self, from: Option<String>, cx: &mut Context<Self>) {
        let args = json!({"glow": self.pick, "from": from});
        self.ask("look_at_glow", args, cx);
    }

    fn set_clock(&mut self, clock: Option<f64>, cx: &mut Context<Self>) {
        self.view.clock = clock;
        self.tell(cx);
        cx.notify();
    }

    // ── Typing ──────────────────────────────────────────────────────────

    /// Writes any field still being typed in.
    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().cloned().collect();
        keys.iter().for_each(|path| self.finish_field(path, cx));
    }

    fn finish_field(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(input) = self.inputs.get_mut(path) else {
            return;
        };
        let Some(raw) = input.control.read(cx).text() else {
            return;
        };
        if raw == input.value {
            return;
        }
        // Put back, and filled again from the document if this goes through.
        let was = input.value.clone();
        input.control.update(cx, |c, cx| c.set_text(&was, cx));
        self.put(path, &raw, cx);
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        let number = raw.trim().parse::<f64>().ok().filter(|n| n.is_finite());
        if let Some(own) = path.strip_prefix("own:") {
            match (own, number) {
                ("clock", Some(n)) => self.set_clock(Some(n), cx),
                ("width", Some(n)) => {
                    self.view.width = n.clamp(0.2, 60.0) as f32;
                    self.tell(cx);
                }
                _ => self.refused = Some("Write a number, such as 2.5".into()),
            }
            return cx.notify();
        }
        if let Some(own) = path.strip_prefix("body:") {
            let value = match (own, number) {
                ("saves", _) => json!(raw == "true"),
                (_, Some(number)) => json!(number),
                _ => {
                    self.refused = Some("Write a number, such as 180".into());
                    return cx.notify();
                }
            };
            let target = format!(
                "actor:{}/LuminousBody",
                self.open.clone().unwrap_or_default()
            );
            let args = json!({"target": target, "path": format!("body.{own}"), "value": value});
            return self.ask("set_property", args, cx);
        }
        let Some(event) = self.event() else {
            return;
        };
        if let Some(stroke) = path.strip_prefix("stroke:") {
            match form::stroke(event, stroke, raw) {
                Ok(change) => self.change(change, cx),
                Err(why) => self.refused = Some(why),
            }
            return cx.notify();
        }
        let groups = form::groups(event);
        let field = groups.iter().flat_map(|(_, f)| f).find(|f| f.path == path);
        if let Some(field) = field {
            match form::write(field, raw) {
                Ok(change) => self.change(change, cx),
                Err(why) => self.refused = Some(why),
            }
        }
        cx.notify();
    }

    fn input(
        &mut self,
        path: &str,
        label: &'static str,
        value: &str,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, key) = (self.kit.clone(), path.to_string());
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let text = TextField {
                    enabled: true,
                    font_size: Some(12.),
                    ..Default::default()
                };
                let mut field = StitchControl::new(Control::Field(text), kit, window, cx);
                field.size = Some((width.into(), 26.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            });
            cx.subscribe_in(
                &control,
                window,
                move |this, _, event: &ControlEvent, window, cx| {
                    if matches!(
                        event,
                        ControlEvent::Accepted | ControlEvent::EditingFinished
                    ) {
                        this.finish_field(&key, cx);
                    }
                    if matches!(event, ControlEvent::Accepted) {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                control,
                value: String::new(),
            }
        });
        if input.value != value {
            input.value = value.into();
            (input.control).update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    /// A list to choose from. What was chosen goes to [`Self::chosen`].
    fn combo(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        options: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let at = options.iter().position(|(v, _)| v == value);
        let next = Combo {
            enabled: true,
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: at.unwrap_or_default(),
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, key) = (self.kit.clone(), path.to_string());
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((180., 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    this.chosen(&key, *index, cx);
                }
            })
            .detach();
            Input {
                control,
                value: String::new(),
            }
        });
        let stale = matches!(&input.control.read(cx).control, Control::Combo(old)
            if old.model != next.model || old.current_index != next.current_index);
        if stale {
            input.control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.control.clone()
    }

    /// Acts on the choice `index` of the list at `path`.
    fn chosen(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        if path == "own:open" {
            if let Some((id, _)) = self.round().get(index).cloned() {
                self.finish_fields(cx);
                cx.emit(Ask::Do("select_actor", json!({"actorId": id})));
                self.show(Some(id), cx);
            }
        } else if path == "/mark/kind"
            && let Some((key, _)) = form::MARKS.get(index)
        {
            self.put(path, key, cx);
        }
    }

    /// Every sphere, the ones that glow first.
    fn round(&self) -> Vec<(String, String)> {
        let glows = |id: &str| self.bodies.iter().any(|(b, _)| b == id);
        let all = self.actors.iter().filter(|a| a.round);
        let (on, off): (Vec<_>, Vec<_>) = all
            .map(|a| (a.id.clone(), a.name.clone()))
            .partition(|(id, _)| glows(id));
        on.into_iter().chain(off).collect()
    }

    /// The slider over the clock.
    fn slider(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<StitchControl> {
        let body = self.body();
        let (period, events) = body.map_or((0.0, &[][..]), |b| (b.period, &b.events));
        let (from, to) = form::reel(period, events);
        let next = Slider {
            value: self.view.clock.unwrap_or(0.0),
            from: from.into(),
            to: to.into(),
            step_size: f64::from(to - from) / 2000.0,
            enabled: !self.running,
            ..Default::default()
        };
        let kit = self.kit.clone();
        let input = self.inputs.entry("own:slide".into()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Slider(next.clone()), kit, window, cx);
                view.set_accessible_name(Some("Time on the clock".into()), cx);
                view
            });
            cx.subscribe(&control, |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Moved(seconds) = event {
                    this.set_clock(Some((seconds * 10.0).round() / 10.0), cx);
                }
            })
            .detach();
            Input {
                control,
                value: String::new(),
            }
        });
        let wide = (self.width - 330.).clamp(120., 900.);
        input.control.update(cx, |view, cx| {
            view.size = Some((wide, 26.));
            if let Control::Slider(old) = &mut view.control {
                let same = (old.value - next.value).abs() < 0.05
                    && (old.from, old.to, old.enabled) == (next.from, next.to, next.enabled);
                if !same {
                    *old = Slider {
                        state: old.state.clone(),
                        ..next
                    };
                    cx.notify();
                }
            }
        });
        input.control.clone()
    }

    // ── The curve under the pointer ─────────────────────────────────────

    /// Where the pointer is on the chart, as shares of it.
    fn on_chart(&self, at: Point<Pixels>) -> ((f32, f32), (f32, f32)) {
        let chart = self.chart.get();
        let wide = f32::from(chart.size.width).max(1.);
        let high = f32::from(chart.size.height).max(1.);
        let x = f32::from(at.x - chart.left()) / wide;
        let y = 1. - f32::from(at.y - chart.top()) / high;
        ((x, y), (9. / wide, 9. / high))
    }

    fn press_curve(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let Some(mut glow) = self.event().cloned() else {
            return;
        };
        if glow.cooling.is_empty() {
            return;
        }
        let (at, near) = self.on_chart(event.position);
        let held = form::grab(&glow, at, near);
        if event.click_count == 2 {
            // Twice on a point takes it away.
            if let Some(held) = held
                && glow.cooling.len() > 1
            {
                glow.cooling.remove(held);
                self.held = None;
                self.change(json!({"cooling": glow.cooling}), cx);
            }
            return;
        }
        let held = held.unwrap_or_else(|| {
            let (points, place) = form::added(&glow, at);
            glow.cooling = points;
            place
        });
        self.held = Some((held, glow));
        cx.notify();
    }

    fn drag_curve(&mut self, at: Point<Pixels>, finish: bool, cx: &mut Context<Self>) {
        let (at, _) = self.on_chart(at);
        let Some((held, glow)) = &mut self.held else {
            return;
        };
        glow.cooling = form::moved(glow, *held, at);
        if finish {
            let cooling = glow.cooling.clone();
            self.held = None;
            if self.event().is_some_and(|e| e.cooling != cooling) {
                self.change(json!({ "cooling": cooling }), cx);
            }
        }
        cx.notify();
    }
}

/// The spheres and places of a scene, and the bodies that glow.
fn read(project: &Value) -> (Vec<Place>, Vec<(String, LuminousBody)>) {
    let (mut places, mut bodies) = (vec![], vec![]);
    for actor in project["actors"].as_array().into_iter().flatten() {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let id = text(&actor["id"]);
        let mut place = Place {
            id: id.clone(),
            name: text(&actor["name"]),
            round: false,
            site: false,
        };
        for part in actor["components"].as_array().into_iter().flatten() {
            match part["component"].as_str() {
                Some("Look") => place.round = part["visual"]["shape"] == "Sphere",
                Some("GlowSite") => place.site = true,
                Some("LuminousBody") => {
                    let body = LuminousBody::deserialize(&part["body"]).unwrap_or_default();
                    bodies.push((id.clone(), body));
                }
                _ => {}
            }
        }
        if place.round || place.site {
            places.push(place);
        }
    }
    (places, bodies)
}

impl Focusable for GlowsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::read;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::luminous::{GlowKind, GlowSite, LuminousBody};
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::scene::{Mode, Visual};
    use serde_json::json;

    #[test]
    fn it_finds_the_spheres_the_places_and_what_glows() {
        let mut project = Project::starter("Sky", Mode::ThreeD);
        let scene = project.active_scene_mut();
        scene.actors.clear();
        let look = Visual::Sphere {
            color: "#FFFFFF".into(),
            radius: 5.0,
        };
        let mut moon = Actor::new("Moon", look.clone());
        let body = LuminousBody {
            events: vec![GlowKind::Fissure.about([0.0, 0.0])],
            ..LuminousBody::default()
        };
        moon.components.insert(ActorComponent::LuminousBody {
            body: Box::new(body.clone()),
        });
        scene.add_actor(moon);
        scene.add_actor(Actor::new("Ball", look));
        let cube = Visual::Cuboid {
            color: "#FFFFFF".into(),
            size: [1.0; 3],
        };
        let mut town = Actor::new("Town", cube.clone());
        town.components.insert(ActorComponent::GlowSite {
            site: GlowSite::default(),
        });
        scene.add_actor(town);
        scene.add_actor(Actor::new("Crate", cube));
        let state = json!({"actors": project.active_scene().actors});
        let (places, bodies) = read(&state);
        let seen: Vec<_> = (places.iter())
            .map(|p| (p.name.as_str(), p.round, p.site))
            .collect();
        assert_eq!(
            seen,
            [
                ("Moon", true, false),
                ("Ball", true, false),
                ("Town", false, true)
            ]
        );
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].1, body);
    }
}

//! The Cutscenes panel: a scene's reels on a timeline, previewed in the
//! scene view. Every finished change replaces the open reel in one undo step.
mod fields;
mod lanes;
mod model;

use crate::{
    Editor, Tab, frame,
    workspace::{PanelId, tool, tool_with_id},
};
use blockloom_core::cinematic::Cutscene;
use blockloom_protocol::{CutsceneView, SceneCamera};
use blockstitch_gpui::controls::{ControlEvent, EditAction, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field};
use fields::Slot;
use gpui::{prelude::*, *};
use model::{Drag, Pick, Row, Span};
use serde_json::{Value, json};
use std::{cell::Cell, collections::HashMap, rc::Rc, time::Instant};

/// Narrower than this, the fields go under the timeline.
const WIDE: f64 = 640.;
/// Wide enough for a refusal to fit whole in the bar.
const ROOMY: f64 = 900.;

pub(super) enum Action {
    /// Replace the named reel, or add one.
    Save(Option<String>, Box<Cutscene>),
    Remove(String),
    Show(Option<CutsceneView>),
    /// Bring up the scene view.
    Watch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Choice {
    Reel,
    Camera,
    Volume,
}

struct Input {
    field: Entity<StitchControl>,
    /// The reel and the thing on it that this shows.
    owner: (String, Option<Pick>),
    value: String,
}

pub(super) struct Cutscenes {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    /// The scene and its reels as last read, and whether an edit since then
    /// is still on its way to the project.
    scene: Value,
    seen: Value,
    sent_edit: bool,
    reels: Vec<Cutscene>,
    open: String,
    pick: Option<Pick>,
    /// Seconds in; from `since` on while playing.
    time: f32,
    since: Option<Instant>,
    follow: bool,
    /// Whether the panel is on screen, and what the scene view was last told.
    shown: bool,
    told: Option<CutsceneView>,
    drag: Option<Drag>,
    draft: Option<Cutscene>,
    /// None fits the whole reel.
    span: Option<Span>,
    area: Rc<Cell<Bounds<Pixels>>>,
    inputs: HashMap<Slot, Input>,
    choices: HashMap<Choice, Entity<StitchControl>>,
    actors: Vec<String>,
    volumes: Vec<String>,
    flat: bool,
    running: bool,
    camera: SceneCamera,
    heard: Value,
    problem: Option<String>,
}

impl EventEmitter<Action> for Cutscenes {}

impl Editor {
    pub(crate) fn ensure_cutscenes(&mut self, cx: &mut Context<Self>) -> Entity<Cutscenes> {
        if let Some(panel) = &self.cutscenes {
            return panel.clone();
        }
        let panel = cx.new(|cx| Cutscenes::new(self.kit.clone(), cx));
        let main = self.main_window;
        cx.subscribe(&panel, move |this, source, event: &Action, cx| {
            if this.cutscenes.as_ref() != Some(&source) {
                return;
            }
            match event {
                Action::Save(name, reel) => {
                    this.request("set_cutscene", json!({"name": name, "cutscene": reel}), cx)
                }
                Action::Remove(name) => this.request("remove_cutscene", json!({"name": name}), cx),
                Action::Show(view) => this.request("show_cutscene", json!({"view": view}), cx),
                Action::Watch => {
                    // The panel may sit in its own window; the scene view is in the main one.
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |this, window, cx| this.watch_scene(window, cx));
                    });
                }
            }
        })
        .detach();
        self.cutscenes = Some(panel.clone());
        self.sync_cutscenes(cx);
        panel
    }

    pub(super) fn sync_cutscenes(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.cutscenes {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// The scene view shows a reel only while the panel is open.
    pub(super) fn show_cutscenes(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Cutscenes);
        if let Some(panel) = &self.cutscenes
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| panel.set_shown(shown, cx));
        }
    }

    /// Makes sure the scene view is up and is the editor's own view.
    fn watch_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.leave_game_camera() {
            self.apply_scene(cx);
        }
        if !self.workspace.game_shown() {
            self.select_tab(Tab::Game, window, cx);
            if let Some(panel) = &self.cutscenes {
                panel.read(cx).focus.clone().focus(window, cx);
            }
        }
        cx.notify();
    }
}

fn names(actors: &Value, with: Option<&str>) -> Vec<String> {
    let actors = actors.as_array().into_iter().flatten();
    let mut names: Vec<String> = actors
        .filter(|actor| {
            with.is_none_or(|wanted| {
                let parts = actor["components"].as_array().into_iter().flatten();
                parts.into_iter().any(|c| c["component"] == wanted)
            })
        })
        .filter_map(|actor| actor["name"].as_str().map(str::to_owned))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// Where the game's own camera stands, until the scene view says where it is.
fn game_camera(world: &Value) -> SceneCamera {
    let camera = &world["camera"];
    let at = |name: &str| serde_json::from_value(camera[name].clone()).unwrap_or_default();
    if world["mode"] == "TwoD" {
        return SceneCamera::default();
    }
    SceneCamera {
        position: at("position"),
        look: at("look_at"),
        fov: camera["fov"].as_f64().unwrap_or(75.) as f32,
        ..SceneCamera::default()
    }
}

impl Cutscenes {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            scene: Value::Null,
            seen: Value::Null,
            sent_edit: false,
            reels: vec![],
            open: String::new(),
            pick: None,
            time: 0.,
            since: None,
            follow: false,
            shown: false,
            told: None,
            drag: None,
            draft: None,
            span: None,
            area: Default::default(),
            inputs: HashMap::new(),
            choices: HashMap::new(),
            actors: vec![],
            volumes: vec![],
            flat: false,
            running: false,
            camera: SceneCamera::default(),
            heard: Value::Null,
            problem: None,
        }
    }

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = &state["project"];
        let world = &project["world"];
        let scene = &project["active_scene"];
        if self.scene != *scene {
            self.scene = scene.clone();
            self.open.clear();
            self.rewind();
        }
        if self.seen != world["cutscenes"] || self.sent_edit {
            self.sent_edit = false;
            self.seen = world["cutscenes"].clone();
            self.reels = serde_json::from_value(self.seen.clone()).unwrap_or_default();
            self.drop_drag();
        }
        if self.reel().is_none() {
            self.open = self
                .reels
                .first()
                .map(|r| r.name.clone())
                .unwrap_or_default();
            self.rewind();
        }
        self.settle();
        self.actors = names(&project["actors"], None);
        self.volumes = names(&project["actors"], Some("Volume"));
        self.flat = world["mode"] == "TwoD";
        self.running = state["running"] == true;
        if self.running {
            self.pause();
        }
        let camera = &state["scene_camera"];
        if self.heard != *camera {
            self.heard = camera.clone();
            // Steering the view takes the camera from the reel.
            if camera["following"] == false && self.follow {
                self.pause();
                self.follow = false;
            }
        }
        self.camera = serde_json::from_value(camera.clone()).unwrap_or_else(|_| game_camera(world));
        self.tell(cx);
        cx.notify();
    }

    fn rewind(&mut self) {
        self.since = None;
        self.time = 0.;
        self.pick = None;
        self.span = None;
        self.drop_drag();
    }

    fn drop_drag(&mut self) {
        self.drag = None;
        self.draft = None;
    }

    /// Lets go of what the reel no longer has.
    fn settle(&mut self) {
        let length = self.length();
        self.time = self.time.min(length);
        self.pick = self
            .pick
            .filter(|pick| self.reel().is_some_and(|reel| pick.exists(reel)));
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
        self.choices.clear();
        cx.notify();
    }

    fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        if !shown {
            self.pause();
            self.follow = false;
            self.drop_drag();
        }
        self.tell(cx);
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .values()
            .any(|input| input.field.focus_handle(cx).is_focused(window))
    }

    fn reel(&self) -> Option<&Cutscene> {
        self.reels.iter().find(|reel| reel.name == self.open)
    }

    fn length(&self) -> f32 {
        self.reel().map_or(0., Cutscene::length)
    }

    fn now(&self) -> f32 {
        let Some(since) = self.since else {
            return self.time.min(self.length());
        };
        // Hundredths, so what is added or paused mid-play gets a clean time.
        let ran = self.time + since.elapsed().as_secs_f32();
        ((ran * 100.).round() / 100.).min(self.length())
    }

    fn pause(&mut self) {
        self.time = self.now();
        self.since = None;
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        if self.since.is_some() {
            self.pause();
        } else if self.reel().is_some() && !self.running {
            if self.time >= self.length() - 0.01 {
                self.time = 0.;
            }
            self.since = Some(Instant::now());
            self.follow = true;
            cx.emit(Action::Watch);
        }
        self.tell(cx);
        cx.notify();
    }

    fn look_through(&mut self, cx: &mut Context<Self>) {
        self.follow = !self.follow && self.reel().is_some() && !self.running;
        if self.follow {
            cx.emit(Action::Watch);
        }
        self.tell(cx);
        cx.notify();
    }

    fn seek(&mut self, time: f32, cx: &mut Context<Self>) {
        self.time = time.clamp(0., self.length());
        if self.since.is_some() {
            self.since = Some(Instant::now());
            self.told = None;
        }
        self.tell(cx);
        cx.notify();
    }

    /// Keeps the scene view on the open reel. A playing world runs its own
    /// clock, so it hears of play once and not of every frame.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let playing = self.since.is_some();
        let view = self.shown.then(|| CutsceneView {
            name: self.open.clone(),
            time: self.now(),
            playing,
            follow: self.follow,
            shot: self.pick.and_then(Pick::shot),
            key: match self.pick {
                Some(Pick::Key { key, .. }) => Some(key),
                _ => None,
            },
        });
        let ran_on = match (&self.told, &view) {
            (Some(told), Some(view)) if told.playing && playing => {
                CutsceneView {
                    time: told.time,
                    ..view.clone()
                } == *told
            }
            _ => false,
        };
        if view != self.told && !ran_on {
            self.told = view.clone();
            cx.emit(Action::Show(view));
        }
    }

    /// Changes the open reel, as one undo step.
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Cutscene) -> Result<Option<Pick>, String>,
    ) {
        let Some(index) = self.reels.iter().position(|r| r.name == self.open) else {
            return;
        };
        let mut reel = self.reels[index].clone();
        self.problem = None;
        match edit(&mut reel) {
            Ok(pick) => {
                self.pick = pick;
                self.save(index, reel, cx);
            }
            Err(problem) => self.problem = Some(problem),
        }
        self.tell(cx);
        cx.notify();
    }

    fn save(&mut self, index: usize, mut reel: Cutscene, cx: &mut Context<Self>) {
        reel.normalize();
        if reel == self.reels[index] {
            return;
        }
        let taken = self
            .reels
            .iter()
            .enumerate()
            .any(|(i, r)| i != index && r.name.eq_ignore_ascii_case(&reel.name));
        if taken {
            self.problem = Some(format!("\"{}\" is taken: pick another name", reel.name));
            return;
        }
        let was = std::mem::replace(&mut self.open, reel.name.clone());
        self.reels[index] = reel.clone();
        self.sent_edit = true;
        self.settle();
        cx.emit(Action::Save(Some(was), Box::new(reel)));
    }

    /// Adds a reel under a name of its own and opens it.
    fn create(&mut self, mut reel: Cutscene, cx: &mut Context<Self>) {
        reel.name = model::free_name(&reel.name, |name| {
            self.reels.iter().any(|r| r.name.eq_ignore_ascii_case(name))
        });
        reel.normalize();
        self.open = reel.name.clone();
        self.rewind();
        self.problem = None;
        self.reels.push(reel.clone());
        self.sent_edit = true;
        cx.emit(Action::Save(None, Box::new(reel)));
        self.tell(cx);
        cx.notify();
    }

    fn new_reel(&mut self, cx: &mut Context<Self>) {
        let mut reel = Cutscene {
            duration: 5.,
            ..Cutscene::default()
        };
        // Starts on what the scene view shows, so there is something to play.
        let _ = model::add(&mut reel, Row::Shots, 0., &self.camera, "");
        self.create(reel, cx);
    }

    fn delete_reel(&mut self, cx: &mut Context<Self>) {
        let name = std::mem::take(&mut self.open);
        self.reels.retain(|reel| reel.name != name);
        self.open = self
            .reels
            .first()
            .map(|r| r.name.clone())
            .unwrap_or_default();
        self.rewind();
        self.sent_edit = true;
        cx.emit(Action::Remove(name));
        self.tell(cx);
        cx.notify();
    }

    fn add(&mut self, row: Row, cx: &mut Context<Self>) {
        let (time, camera) = (self.now(), self.camera);
        let volume = self.volumes.first().cloned().unwrap_or_default();
        self.change(cx, |reel| {
            model::add(reel, row, time, &camera, &volume).map(Some)
        });
        // Lands on a new shot, so the view and the next key are in it.
        if row == Row::Shots
            && let Some(start) = self.reel().and_then(|reel| self.pick?.time(reel))
        {
            self.seek(start, cx);
        }
    }

    /// Reframes the picked key, or keys the picked shot at the playhead.
    fn take_view(&mut self, cx: &mut Context<Self>) {
        let camera = self.camera;
        let Some(Pick::Key { shot, key }) = self.pick else {
            return self.add(Row::Keys, cx);
        };
        self.change(cx, |reel| {
            let old = &mut reel.shots[shot].path[key];
            *old = model::key_of(&camera, old.at);
            Ok(Some(Pick::Key { shot, key }))
        });
    }

    fn split(&mut self, cx: &mut Context<Self>) {
        let time = self.now();
        self.change(cx, |reel| {
            reel.split(time).map(|shot| Some(Pick::Shot(shot)))
        });
    }

    fn duplicate(&mut self, cx: &mut Context<Self>) {
        match self.pick {
            None => {
                if let Some(reel) = self.reel().cloned() {
                    self.create(reel, cx);
                }
            }
            Some(Pick::Shot(index)) => self.change(cx, |reel| {
                let copy = reel.shots[index].clone();
                reel.insert_shot(index + 1, copy)?;
                Ok(Some(Pick::Shot(index + 1)))
            }),
            _ => {}
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if let Some(pick) = self.pick {
            self.change(cx, |reel| model::remove(reel, pick).map(|()| None));
        }
    }

    fn choose(&mut self, choice: Choice, index: usize, name: String, cx: &mut Context<Self>) {
        match (choice, self.pick) {
            (Choice::Reel, _) => {
                if self.open != name {
                    self.open = name;
                    self.rewind();
                    self.problem = None;
                    self.tell(cx);
                }
            }
            // The first row is the shot's own keys.
            (Choice::Camera, Some(Pick::Shot(shot))) if index == 0 => {
                let camera = self.camera;
                self.change(cx, |reel| {
                    if reel.shots[shot].path.is_empty() {
                        reel.shots[shot].put_key(model::key_of(&camera, 0.))?;
                    }
                    Ok(Some(Pick::Shot(shot)))
                });
            }
            (Choice::Camera, Some(Pick::Shot(shot))) => self.change(cx, |reel| {
                reel.shots[shot].camera = name;
                reel.shots[shot].path.clear();
                Ok(Some(Pick::Shot(shot)))
            }),
            (Choice::Volume, Some(Pick::Volume(i))) => self.change(cx, |reel| {
                reel.volumes[i].volume = name;
                Ok(Some(Pick::Volume(i)))
            }),
            _ => {}
        }
        cx.notify();
    }

    /// Writes any field still being typed in, before something else reads
    /// or changes the reel.
    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let slots: Vec<Slot> = self.inputs.keys().copied().collect();
        for slot in slots {
            self.finish_field(slot, cx);
        }
    }

    fn finish_field(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let Some(input) = self.inputs.get_mut(&slot) else {
            return;
        };
        let raw = input.field.read(cx).text().unwrap_or_default();
        if raw == input.value {
            return;
        }
        // Put back, and filled again from the reel if this goes through.
        let was = input.value.clone();
        input.field.update(cx, |field, cx| field.set_text(&was, cx));
        let (reel, owner) = input.owner.clone();
        if reel != self.open {
            return;
        }
        let picked = self.pick;
        self.change(cx, |reel| fields::write(reel, owner, slot, &raw));
        if picked != owner {
            self.pick = picked;
            self.settle();
        }
    }

    fn field(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let reel = self.draft.as_ref().or_else(|| self.reel())?;
        let value = fields::text(reel, self.pick, slot)?;
        let owner = (self.open.clone(), self.pick);
        let kit = self.kit.clone();
        let input = self.inputs.entry(slot).or_insert_with(|| {
            let field = cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        font_size: Some(12.),
                        placeholder_text: slot.placeholder().into(),
                        ..Default::default()
                    }),
                    kit,
                    window,
                    cx,
                );
                field.size = Some((118., 26.));
                field.set_accessible_name(Some(slot.label().into()), cx);
                field
            });
            cx.subscribe_in(
                &field,
                window,
                move |this, _, event: &ControlEvent, window, cx| {
                    if matches!(
                        event,
                        ControlEvent::Accepted | ControlEvent::EditingFinished
                    ) {
                        this.finish_field(slot, cx);
                    }
                    if matches!(event, ControlEvent::Accepted) {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                field,
                owner: Default::default(),
                value: String::new(),
            }
        });
        if input.owner != owner || input.value != value {
            input.owner = owner;
            input.value = value;
            input.field.update(cx, |f, cx| f.set_text(&input.value, cx));
        }
        Some(self.labeled(slot.label(), self.inputs[&slot].field.clone()))
    }

    fn labeled(&self, label: &'static str, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .text_color(self.kit.c("textDim"))
            .child(label)
            .child(control)
    }

    fn combo(
        &mut self,
        choice: Choice,
        model: Vec<String>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (label, width) = match choice {
            Choice::Reel => ("Cutscene", 150.),
            Choice::Camera => ("Camera", 118.),
            Choice::Volume => ("Volume", 118.),
        };
        let next = Combo {
            enabled: true,
            model,
            current_index: index,
            font_size: Some(12.),
            ..Default::default()
        };
        let kit = self.kit.clone();
        let control = self.choices.entry(choice).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((width, 26.));
                view
            });
            cx.subscribe(&control, move |this, source, event: &ControlEvent, cx| {
                let picked = match (event, &source.read(cx).control) {
                    (ControlEvent::Selected(index), Control::Combo(combo)) => {
                        combo.model.get(*index).map(|name| (*index, name.clone()))
                    }
                    _ => None,
                };
                if let Some((index, name)) = picked {
                    this.finish_fields(cx);
                    this.choose(choice, index, name, cx);
                }
            })
            .detach();
            control
        });
        let stale = matches!(&control.read(cx).control, Control::Combo(old)
            if old.model != next.model || old.current_index != next.current_index);
        if stale {
            control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        control.clone()
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, false, true)
            .tab_index(0)
            .bg(self.kit.c("panelRaised"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.finish_fields(cx);
                this.focus.focus(window, cx);
                run(this, cx);
            }))
    }

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let names: Vec<String> = self.reels.iter().map(|r| r.name.clone()).collect();
        let index = names.iter().position(|n| *n == self.open).unwrap_or(0);
        let picker = self.combo(Choice::Reel, names, index, window, cx);
        let kit = &self.kit;
        let wide = self.width >= WIDE;
        let playing = self.since.is_some();
        let live = !self.running;
        let reel = self.reel();
        let now = self.now();
        let mut readout = format!("{} / {}", model::clock(now), model::clock(self.length()));
        if let Some(scale) = reel.and_then(|r| r.scale_at(now)).filter(|s| *s != 1.) {
            readout.push_str(&format!("  {scale}x"));
        }
        let signal = reel.filter(|_| playing).and_then(|r| model::fired(r, now));
        let transport = |id, glyph: &str, on, run: fn(&mut Self, &mut Context<Self>)| {
            tool(kit, id, glyph, on, false)
                .tab_index(0)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.finish_fields(cx);
                    this.focus.focus(window, cx);
                    run(this, cx);
                }))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .child(picker)
            .child(transport("New cutscene", "plus", false, Self::new_reel))
            .child(div().w(px(6.)))
            .child(transport(
                "Back to the start",
                "skip-back",
                false,
                |t, cx| t.seek(0., cx),
            ))
            .child(
                transport(
                    if playing {
                        "Pause"
                    } else {
                        "Play in the scene view"
                    },
                    if playing { "pause" } else { "play" },
                    false,
                    Self::play,
                )
                .when(!live, |b| b.opacity(0.4)),
            )
            .child(
                transport(
                    "Look through the camera",
                    "eye",
                    self.follow,
                    Self::look_through,
                )
                .when(!live, |b| b.opacity(0.4)),
            )
            .child(
                div()
                    .px_1()
                    .font_family("monospace")
                    .text_size(px(11.))
                    .child(readout),
            )
            .children(signal.map(|name| {
                div()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(kit.c("selection"))
                    .text_size(px(11.))
                    .truncate()
                    .child(name.to_owned())
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .truncate()
                    .text_color(kit.c("danger"))
                    .children(self.problem.clone().filter(|_| self.width >= ROOMY)),
            )
            .when(!live && wide, |bar| {
                bar.child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child("Stop the game to preview"),
                )
            })
            .child(transport(
                "Split at the playhead",
                "scissors",
                false,
                Self::split,
            ))
            .child(transport("Fit the timeline", "maximize", false, |t, cx| {
                t.span = None;
                cx.notify();
            }))
    }

    /// The picked thing's fields, or the cutscene's own.
    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let reel = self.draft.as_ref().or_else(|| self.reel())?.clone();
        let pick = self.pick;
        let title = match pick {
            None => "Cutscene".to_owned(),
            Some(Pick::Shot(i)) => format!("Shot {} of {}", i + 1, reel.shots.len()),
            Some(Pick::Key { shot, .. }) => format!("Camera key in shot {}", shot + 1),
            Some(Pick::Signal(_)) => "Signal".into(),
            Some(Pick::Slow(_)) => "Slow motion".into(),
            Some(Pick::Volume(_)) => "Volume weight".into(),
        };
        let mut rows = vec![];
        if let Some(Pick::Shot(i)) = pick {
            let shot = &reel.shots[i];
            let mut choices = vec!["Its own keys".to_owned()];
            choices.extend(self.actors.iter().cloned());
            let index = if shot.path.is_empty() {
                let at = choices
                    .iter()
                    .skip(1)
                    .position(|name| name.eq_ignore_ascii_case(&shot.camera));
                at.map(|at| at + 1).unwrap_or_else(|| {
                    choices.push(match shot.camera.as_str() {
                        "" => "None".into(),
                        missing => format!("{missing} (missing)"),
                    });
                    choices.len() - 1
                })
            } else {
                0
            };
            let combo = self.combo(Choice::Camera, choices, index, window, cx);
            rows.push(self.labeled("Camera", combo));
        }
        for slot in fields::slots(&reel, pick, self.flat) {
            rows.extend(self.field(slot, window, cx));
        }
        if let Some(Pick::Volume(i)) = pick {
            let mut choices = self.volumes.clone();
            let name = &reel.volumes[i].volume;
            let index = choices.iter().position(|n| n.eq_ignore_ascii_case(name));
            let index = index.unwrap_or_else(|| {
                choices.push(name.clone());
                choices.len() - 1
            });
            let combo = self.combo(Choice::Volume, choices, index, window, cx);
            rows.push(self.labeled("Volume", combo));
        }
        let mut buttons = div().flex().flex_wrap().gap_1().pt_1();
        match pick {
            None => {
                buttons = buttons
                    .child(self.button("reel-copy", "Duplicate", "copy", cx, Self::duplicate))
                    .child(self.button("reel-delete", "Delete", "trash", cx, Self::delete_reel));
            }
            Some(Pick::Shot(_)) => {
                buttons = buttons
                    .child(self.button("shot-key", "Key the view", "camera", cx, Self::take_view))
                    .child(self.button("shot-copy", "Duplicate", "copy", cx, Self::duplicate));
            }
            Some(Pick::Key { .. }) => {
                buttons = buttons.child(self.button(
                    "key-view",
                    "Take the view",
                    "camera",
                    cx,
                    Self::take_view,
                ));
            }
            _ => {}
        }
        if pick.is_some() {
            buttons =
                buttons.child(self.button("pick-remove", "Remove", "trash", cx, Self::remove));
        }
        let dim = self.kit.c("textDim");
        let hint = match pick {
            None => Some("Start it with the play cutscene block."),
            Some(Pick::Signal(_)) => Some("Runs the when cutscene signal blocks."),
            Some(Pick::Key { .. }) => {
                Some("Move the scene view to the frame you want, then take it.")
            }
            _ => None,
        };
        let wide = self.width >= WIDE;
        Some(
            div()
                .id("cutscene-details")
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .list_scroll_y(window, cx)
                .border_color(self.kit.c("borderSoft"))
                .when(wide, |d| d.w(px(246.)).flex_none().h_full().border_l_1())
                .when(!wide, |d| d.w_full().flex_1().min_h_0().border_t_1())
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(rows)
                .child(buttons)
                .children(hint.map(|text| div().flex_none().text_color(dim).child(text))),
        )
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = event.keystroke.modifiers;
        if m.control || m.alt || m.platform || !self.focus.is_focused(window) {
            return;
        }
        let step = if m.shift { 1. } else { 0.1 };
        match event.keystroke.key.as_str() {
            "space" => self.play(cx),
            "left" => self.seek(self.now() - step, cx),
            "right" => self.seek(self.now() + step, cx),
            "home" => self.seek(0., cx),
            "end" => self.seek(self.length(), cx),
            "delete" | "backspace" => self.remove(cx),
            "s" => self.split(cx),
            "k" => self.add(Row::Keys, cx),
            "escape" => {
                if self.drag.is_some() {
                    self.drop_drag();
                } else {
                    self.pick = None;
                    self.tell(cx);
                }
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Puts the caret in a new cutscene's name.
    fn name_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if let Some(input) = this.inputs.get(&Slot::Name) {
                    input.field.focus_handle(cx).focus(window, cx);
                    input
                        .field
                        .update(cx, |field, cx| field.edit(EditAction::SelectAll, cx));
                }
            });
        });
    }
}

impl Focusable for Cutscenes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Cutscenes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.since.is_some() {
            if self.now() >= self.length() {
                self.pause();
                self.tell(cx);
            } else {
                window.request_animation_frame();
            }
            let now = self.now();
            if let Some(span) = &mut self.span {
                span.reveal(now);
            }
        }
        let kit = self.kit.clone();
        let panel = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden();
        if self.reel().is_none() {
            return panel
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child("Direct the camera through a scene: cuts, moves, slow motion."),
                )
                .child(
                    frame::button(&kit, "New cutscene", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.new_reel(cx);
                            this.name_it(window, cx);
                        },
                    )),
                );
        }
        let bar = self.bar(window, cx);
        let lanes = self.lanes(cx);
        let details = self.details(window, cx);
        // A roomy bar has space for it, which keeps the timeline still.
        let problem = self
            .problem
            .clone()
            .filter(|_| self.width < ROOMY)
            .map(|text| {
                div()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .text_color(kit.c("danger"))
                    .child(text)
            });
        panel.child(bar).children(problem).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(self.width < WIDE, |d| d.flex_col())
                .child(lanes)
                .children(details),
        )
    }
}
